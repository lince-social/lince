//! Process input permissions are checked separately for each view. The
//! manifest lists expected bytes even on a machine without the full kit.
use super::*;
use crate::{
    dependencies::{Review, Tri},
    logic::{DECISIONS, INVENTORY},
};
use lince_ailuros_package::Inventory;
#[derive(Debug, Clone, Copy, PartialOrd, Ord, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum View {
    Kit,
    Technology,
    Cells,
    Logic,
    Liberty,
    Rules,
    Extraction,
    Devices,
    Geometry,
    LayerMap,
    Memory,
    Fabrication,
    Corner,
}
impl View {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Kit => ".kit",
            Self::Technology | Self::Cells => ".lef",
            Self::Logic => ".cells",
            Self::Liberty => ".lib",
            Self::Rules => ".rules",
            Self::Extraction => ".rcx",
            Self::Devices => ".models",
            Self::Geometry => ".cell.json",
            Self::LayerMap => ".map",
            Self::Memory => ".mem",
            Self::Fabrication => ".terms",
            Self::Corner => ".pvt",
        }
    }
    pub fn checks(self) -> &'static [&'static str] {
        match self {
            Self::Kit => &[
                "floorplan",
                "power distribution",
                "placement",
                "clock distribution",
                "routing",
                "DRC",
                "LVS",
                "extraction",
                "post-route timing",
                "setup",
                "hold",
                "power",
                "thermal",
                "layout exchange",
                "manufacturing review",
            ],
            Self::Technology => &["routing", "floorplan", "extraction", "DRC"],
            Self::Cells => &[
                "placement",
                "clock distribution",
                "routing",
                "layout exchange",
            ],
            Self::Logic => &["synthesis", "equivalence", "gate selection"],
            Self::Liberty => &["synthesis", "setup", "hold", "power"],
            Self::Rules => &["DRC", "LVS", "manufacturing review"],
            Self::Extraction => &["extraction", "post-route timing"],
            Self::Devices => &["circuit", "LVS", "power", "thermal"],
            Self::Geometry => &["DRC", "LVS", "extraction", "layout exchange"],
            Self::LayerMap => &["layout exchange", "readback"],
            Self::Memory => &["memory integration", "equivalence"],
            Self::Fabrication => &["independent manufacture"],
            Self::Corner => &["setup", "hold", "power", "thermal"],
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Terms {
    Local,
    Share,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub view: View,
    pub member: String,
    pub sha256: String,
    pub revision: String,
    pub dependency: String,
    pub license: String,
    pub terms: Terms,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Corner {
    pub liberty: String,
    pub conditions: String,
    pub voltage: f64,
    pub temperature_c: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Process {
    pub id: String,
    pub revision: String,
    pub assets: BTreeMap<String, Asset>,
    pub corners: BTreeMap<String, Corner>,
}
impl Asset {
    fn check(&self, id: &str) -> Result<(), String> {
        if !self.member.starts_with(&format!("{KIT_ROOT}{id}/"))
            || !self.member.ends_with(self.view.extension())
            || self
                .member
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
            || self.sha256.len() != 64
            || !self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(format!("Review the path and SHA-256 of {}.", self.member));
        }
        for (kind, value) in [
            ("revision", &self.revision),
            ("dependency", &self.dependency),
            ("license", &self.license),
        ] {
            campaign::label(kind, value)?
        }
        Ok(())
    }
    pub fn authorize(
        &self,
        inventory: &Inventory,
        review: &Review,
        share: bool,
    ) -> Result<(), String> {
        let name = &self.dependency;
        let item = inventory
            .items
            .iter()
            .find(|d| &d.id == name)
            .ok_or_else(|| format!("Declare {name} in Dependencies."))?;
        if item.sha256.as_ref() != Some(&self.sha256)
            || item.revision != self.revision
            || item.license != self.license
            || item.is_unresolved()
            || review.recorded_at(name) != Some(self.sha256.as_str())
            || review.status(name).available != Tri::Yes
        {
            return Err(format!(
                "Review the exact bytes, revision and local use rights of {name}."
            ));
        }
        if share
            && (self.terms != Terms::Share
                || matches!(item.redistribution.trim().to_ascii_lowercase().as_str(),"no" | "prohibited" | "local" | "restricted" | "forbidden")
                || review.status(name).included != Tri::Yes
                || review.shareable().excluded.contains(name))
        {
            return Err(format!(
                "Withhold {} · rights for {name} do not cover distribution.",
                self.member
            ));
        }
        Ok(())
    }
}
impl Process {
    pub fn path(id: &str) -> String {
        format!("{KIT_ROOT}{id}/library.process.json")
    }
    pub fn read(s: &Session, id: &str) -> Result<Self, String> {
        campaign::name(id)?;
        let process: Self = decode(text(s, &Self::path(id))?.as_bytes())?;
        if process.id != id {
            return Err("Process identity differs from its folder.".into());
        }
        process.validate()?;
        Ok(process)
    }
    pub fn validate(&self) -> Result<(), String> {
        campaign::name(&self.id)?;
        campaign::label("kit revision", &self.revision)?;
        if self.assets.len() > 256 || self.corners.len() > 64 {
            return Err("Use at most 256 named views and 64 corners.".into());
        }
        let mut files = BTreeSet::new();
        for (key, a) in &self.assets {
            campaign::name(key)?;
            a.check(&self.id)?;
            if !files.insert(&a.member) {
                return Err(format!("{} has two view declarations.", a.member));
            }
        }
        for (name, c) in &self.corners {
            campaign::name(name)?;
            for (key, view) in [(&c.liberty, View::Liberty), (&c.conditions, View::Corner)] {
                if self.assets.get(key).is_none_or(|v| v.view != view) {
                    return Err(format!("{name} needs a {view:?} view at {key}."));
                }
            }
            if !(0.01..=100.).contains(&c.voltage) || !(-273.15..=500.).contains(&c.temperature_c) {
                return Err(format!("Review the operating point of {name}."));
            }
        }
        Ok(())
    }
    pub fn selected(&self, c: &Selection) -> Result<BTreeSet<String>, String> {
        c.check()?;
        self.validate()?;
        if c.process != self.id {
            return Err("Select this process identity.".into());
        }
        let mut keys = c.views.clone();
        for name in &c.corners {
            let corner = self
                .corners
                .get(name)
                .ok_or_else(|| format!("Choose a declared process corner. Missing {name}."))?;
            keys.extend([corner.liberty.clone(), corner.conditions.clone()]);
        }
        if let Some(k) = keys.iter().find(|k| !self.assets.contains_key(*k)) {
            return Err(format!("Unknown view {k}."));
        }
        for role in [
            View::Kit,
            View::Technology,
            View::Cells,
            View::Logic,
            View::Rules,
        ] {
            if keys.iter().filter(|k| self.assets[*k].view == role).count() != 1 {
                return Err(format!("Select exactly one {role:?} view."));
            }
        }
        Ok(keys)
    }
    pub fn unavailable(
        &self,
        s: &Session,
        c: &Selection,
        share: bool,
    ) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
        let selected = self.selected(c)?;
        let review = s.verified_review();
        let inv = Inventory::from_json(s.bytes_of(INVENTORY).unwrap_or_default()).ok();
        let mut missing = BTreeMap::<String, BTreeSet<String>>::new();
        for key in selected {
            let a = &self.assets[&key];
            if !s
                .sources()
                .get(&a.member)
                .is_some_and(|m| m.role == Role::Source && m.digest == a.sha256)
                || !inv
                    .as_ref()
                    .is_some_and(|i| a.authorize(i, &review, share).is_ok())
            {
                for check in a.view.checks() {
                    missing
                        .entry((*check).into())
                        .or_default()
                        .insert(a.member.clone());
                }
            }
        }
        Ok(missing)
    }
    pub fn inspect(&self, s: &Session, share: bool) -> Vec<String> {
        let review = s.verified_review();
        let inv = Inventory::from_json(s.bytes_of(INVENTORY).unwrap_or_default())
            .map_err(|e| e.to_string());
        self.assets
            .iter()
            .map(|(name, a)| {
                let state = if s
                    .sources()
                    .get(&a.member)
                    .is_none_or(|v| v.digest != a.sha256 || v.role != Role::Source)
                {
                    Err(format!("Missing or changed {}", a.member))
                } else {
                    inv.as_ref()
                        .map_err(String::clone)
                        .and_then(|inv| a.authorize(inv, &review, share))
                };
                let reason = state.err().map_or_else(
                    || "available".into(),
                    |why| format!("{why} · unavailable {}", a.view.checks().join(", ")),
                );
                format!(
                    "{name} · {:?} · {} · {} · {:?} · {reason}",
                    a.view, a.revision, a.license, a.terms
                )
            })
            .collect()
    }
    pub fn freeze(&self, s: &Session, c: &Selection, share: bool) -> Result<Versions, String> {
        let mut v = Versions::default();
        let review = s.verified_review();
        for path in [Self::path(&self.id), INVENTORY.into(), DECISIONS.into()] {
            v.add(s, &path)?
        }
        if Self::read(s, &self.id)? != *self {
            return Err("Refresh the process revision.".into());
        }
        let inv = Inventory::from_json(s.bytes_of(INVENTORY).ok_or("No inventory.")?)
            .map_err(|e| e.to_string())?;
        for name in self.selected(c)? {
            let a = &self.assets[&name];
            v.add(s, &a.member)?;
            if s.sources()[&a.member].role != Role::Source || v.0[&a.member] != a.sha256 {
                return Err(format!("Rebind {name} to this revision."));
            }
            a.authorize(&inv, &review, share)?
        }
        Ok(v)
    }
    pub fn asset(&self, c: &Selection, view: View) -> Result<&Asset, String> {
        let keys = self.selected(c)?;
        let mut set = self
            .assets
            .iter()
            .filter(|(n, a)| keys.contains(*n) && a.view == view);
        let a = set
            .next()
            .ok_or_else(|| format!("Select a {view:?} view."))?
            .1;
        if set.next().is_some() {
            return Err(format!("Choose just one {view:?}."));
        }
        Ok(a)
    }
}
impl Process {
    /// Independence also needs the design, checking and fabrication
    /// views. A study can omit them without claiming it can be fabricated.
    pub fn independent(&self, s: &Session, c: &Selection) -> Result<Versions, String> {
        let versions = self.freeze(s, c, true)?;
        for role in [
            View::LayerMap,
            View::Extraction,
            View::Devices,
            View::Fabrication,
        ] {
            self.asset(c, role)?;
        }
        let review = s.verified_review();
        for key in self.selected(c)? {
            let id = &self.assets[&key].dependency;
            if let Some(blocked) = review.manufacturing_block(id) {
                return Err(format!("Withhold {key} · {id} · {}", blocked.reason));
            }
        }
        let restrictions = super::sharing::Restrictions::of(s);
        if let Some((p, reason)) = versions
            .0
            .keys()
            .find_map(|p| restrictions.paths.get(p).map(|item| (p, item)))
        {
            return Err(format!("{p} depends on restricted {reason}."));
        }
        Ok(versions)
    }
}

impl View {
    pub fn parse(name: &str) -> Result<Self, String> {
        serde_json::from_value(serde_json::Value::String(name.to_owned()))
            .map_err(|_| format!("Choose a process view type. No type named {name}."))
    }
    pub fn path(self, id: &str, key: &str) -> Result<String, String> {
        campaign::name(id)?;
        campaign::name(key)?;
        Ok(format!("{KIT_ROOT}{id}/{key}{}", self.extension()))
    }
}
impl Process {
    /// Bind an existing source only after a separate Dependencies review.
    /// Neither an example nor choosing a use here creates that decision.
    pub fn bind(
        &mut self,
        s: &Session,
        key: &str,
        role: View,
        item: &str,
        terms: Terms,
    ) -> Result<(), String> {
        let member = role.path(&self.id, key)?;
        let src = s
            .sources()
            .get(&member)
            .ok_or_else(|| format!("Edit {member} first."))?;
        if src.role != Role::Source || src.bytes.is_empty() {
            return Err("Choose a nonempty editable process member.".into());
        }
        let inventory = Inventory::from_json(
            s.bytes_of(INVENTORY)
                .ok_or("Declare the file in Dependencies.")?,
        )
        .map_err(|e| e.to_string())?;
        let d = inventory
            .items
            .iter()
            .find(|d| d.id == item)
            .ok_or_else(|| format!("Declare {item} in Dependencies with payload {member}."))?;
        let asset = Asset {
            view: role,
            member,
            sha256: src.digest.clone(),
            revision: d.revision.clone(),
            dependency: item.into(),
            license: d.license.clone(),
            terms,
        };
        asset.authorize(&inventory, &s.verified_review(), terms == Terms::Share)?;
        let mut next = self.clone();
        next.assets.insert(key.into(), asset);
        next.validate()?;
        *self = next;
        Ok(())
    }
    pub fn add_corner(
        &mut self,
        s: &Session,
        liberty: &str,
        conditions: &str,
    ) -> Result<String, String> {
        let a = self
            .assets
            .get(conditions)
            .filter(|a| a.view == View::Corner)
            .ok_or("Bind a .pvt view.")?;
        let b = self
            .assets
            .get(liberty)
            .filter(|a| a.view == View::Liberty)
            .ok_or("Bind a Liberty file.")?;
        let inv = Inventory::from_json(s.bytes_of(INVENTORY).ok_or("No inventory.")?)
            .map_err(|e| e.to_string())?;
        for asset in [a, b] {
            asset.authorize(&inv, &s.verified_review(), false)?;
            if s.sources()
                .get(&asset.member)
                .is_none_or(|m| m.digest != asset.sha256 || m.role != Role::Source)
            {
                return Err(format!("Rebind {}.", asset.member));
            }
        }
        let point: technology::Conditions = decode(text(s, &a.member)?.as_bytes())?;
        let name = point.corner;
        let mut next = self.clone();
        next.corners.insert(
            name.clone(),
            Corner {
                liberty: liberty.into(),
                conditions: conditions.into(),
                voltage: point.voltage,
                temperature_c: point.temperature_c,
            },
        );
        next.validate()?;
        *self = next;
        Ok(name)
    }
    pub fn save(&self, s: &mut Session) -> Result<(), String> {
        self.validate()?;
        let edit = crate::session::Edit::Source {
            path: Self::path(&self.id),
            bytes: serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?,
        };
        let preview = s.preview(&edit).map_err(|e| e.to_string())?;
        s.apply(preview).map_err(|e| e.to_string())?;
        Ok(())
    }
}
