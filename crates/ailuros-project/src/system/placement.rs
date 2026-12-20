//! Preview concurrent reservations and dependency order without starting any service.
//! An unavailable controller stops only its dependants. Loads on an independent
//! controller still get a turn even when the host cannot boot.
mod startup;
use super::*;
use startup::Startup;
pub const UNITS: [&str; 5] = [
    "memory MiB",
    "bandwidth kbit/s",
    "storage MiB",
    "power mW",
    "cooling mW",
];
pub type Resources = [u64; 5];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Demand {
    pub resources: Resources,
    pub after: BTreeSet<String>,
    pub network: bool,
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub capacity: BTreeMap<String, Resources>,
    pub demand: BTreeMap<String, Demand>,
}
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Conditions {
    pub down: BTreeSet<String>,
    pub offline: bool,
    pub measured_kbps: BTreeMap<String, u64>,
}
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub order: Vec<(String, String)>,
    pub failures: BTreeMap<String, String>,
    pub totals: BTreeMap<String, ([u128; 5], Option<Resources>)>,
    pub links: BTreeMap<String, (u128, u64)>,
}
impl Preview {
    pub fn summary(&self) -> String {
        let mut lines = Vec::new();
        for (host, (amount, limit)) in &self.totals {
            let figures = UNITS
                .iter()
                .enumerate()
                .map(|(i, label)| {
                    let cap = limit.map(|l| l[i]);
                    format!(
                        "{label} {} / {}{}",
                        amount[i],
                        cap.map_or("unknown".into(), |c| c.to_string()),
                        if cap.is_some_and(|c| amount[i] > u128::from(c)) {
                            " OVER"
                        } else {
                            ""
                        }
                    )
                })
                .collect::<Vec<_>>();
            lines.push(format!("{host} · {}", figures.join(" · ")));
        }
        for (link, (wanted, rate)) in &self.links {
            let over = if *wanted > u128::from(*rate) {
                " OVER"
            } else {
                ""
            };
            lines.push(format!(
                "Shared link {link} · {wanted} / {rate} kbit/s{over}"
            ));
        }
        if lines.is_empty() {
            "No quantified assignments".into()
        } else {
            lines.join(" | ")
        }
    }
    pub fn startup(&self) -> String {
        let mut lines = self
            .order
            .iter()
            .enumerate()
            .map(|(i, (name, host))| format!("{}. {name} on {host}", i + 1))
            .collect::<Vec<_>>();
        lines.extend(
            self.failures
                .iter()
                .map(|(s, why)| format!("Blocked {s} · {why}")),
        );
        if lines.is_empty() {
            "No service assigned".into()
        } else {
            lines.join(" | ")
        }
    }
}
impl Plan {
    pub(super) fn validate(&self, system: &SystemRecord) -> Result<(), Error> {
        if self.capacity.len() > MAX_ROWS || self.demand.len() > MAX_ROWS {
            return Err(refuse("Too many service budgets".into()));
        }
        for (host, limit) in &self.capacity {
            name("Budget placement", host)?;
            if limit[0] == 0 {
                return Err(refuse(format!("State usable memory for {host}")));
            }
        }
        for (service, job) in &self.demand {
            if !system.services.iter().any(|s| s.service == *service) {
                return Err(refuse(format!(
                    "Assign {service} to a host or controller first"
                )));
            }
            if job.after.len() > MAX_ROWS {
                return Err(refuse(format!("Too many dependencies for {service}")));
            }
            for dependency in &job.after {
                name("Startup dependency", dependency)?;
            }
        }
        Ok(())
    }
    pub(super) fn blocked(
        &self,
        system: &SystemRecord,
        down: &BTreeSet<String>,
    ) -> BTreeMap<String, String> {
        let mut failed = BTreeMap::new();
        loop {
            let before = failed.len();
            for s in &system.services {
                if failed.contains_key(&s.service) {
                    continue;
                }
                if let Some(p) = std::iter::once(&s.runs_on)
                    .chain(&s.needs)
                    .find(|p| down.contains(*p))
                {
                    failed.insert(s.service.clone(), format!("needs {p}"));
                } else if let Some(required) = self
                    .demand
                    .get(&s.service)
                    .and_then(|d| d.after.iter().find(|name| failed.contains_key(*name)))
                    .cloned()
                {
                    failed.insert(s.service.clone(), format!("depends on {required}"));
                }
            }
            if before == failed.len() {
                return failed;
            }
        }
    }
    fn limit(&self, system: &SystemRecord, host: &str, start: &Startup<'_>) -> Option<Resources> {
        let mut limit = self
            .capacity
            .iter()
            .filter(|(name, _)| start.key(name) == host)
            .map(|(_, &limits)| limits)
            .reduce(|a, b| std::array::from_fn(|i| a[i].min(b[i])))?;
        if let Some(part) = system
            .parts
            .iter()
            .find(|p| start.key(&p.placement) == host)
        {
            for (i, bytes) in [(0, part.memory_bytes), (2, part.storage_bytes)] {
                if let Some(bytes) = bytes {
                    limit[i] = limit[i].min(bytes / (1024 * 1024));
                }
            }
        }
        if let Some(kbps) = start.links.get(host) {
            limit[1] = limit[1].min(*kbps);
        }
        Some(limit)
    }
    pub fn preview(&self, system: &SystemRecord, conditions: &Conditions) -> Preview {
        let mut out = Preview::default();
        let start = Startup::new(system, conditions);
        let mut pending = BTreeMap::new();
        let mut used = BTreeMap::<String, [u128; 5]>::new();
        let mut traffic = BTreeMap::<String, u128>::new();
        out.failures = self.blocked(system, &start.down);
        for s in &system.services {
            let Some(job) = self.demand.get(&s.service) else {
                out.failures
                    .entry(s.service.clone())
                    .or_insert("service demand unknown".into());
                continue;
            };
            let host = start.key(&s.runs_on);
            let limit = self.limit(system, host, &start);
            if let Some(why) = std::iter::once(&s.runs_on)
                .chain(&s.needs)
                .find_map(|p| start.boot.get(start.key(p)))
            {
                out.failures.insert(s.service.clone(), why.clone());
            }
            for link in start.channels(s) {
                let rate = start.links[&link];
                out.links.entry(link).or_insert((0, rate)).0 += u128::from(job.resources[1]);
            }
            let total = out.totals.entry(host.to_owned()).or_insert(([0; 5], limit));
            for (sum, value) in total.0.iter_mut().zip(job.resources) {
                *sum += u128::from(value);
            }
            if out.failures.contains_key(&s.service) {
                continue;
            }
            if conditions.offline && job.network {
                out.failures
                    .insert(s.service.clone(), "requires a network link".into());
                continue;
            }
            if let Some(missing) = job
                .after
                .iter()
                .find(|dep| !system.services.iter().any(|s| s.service == **dep))
            {
                out.failures.insert(
                    s.service.clone(),
                    format!("dependency {missing} is unassigned"),
                );
                continue;
            }
            pending.insert(s.service.clone(), (s, job, limit));
        }
        while !pending.is_empty() {
            let candidate = pending
                .iter()
                .find(|(_, (_, job, _))| job.after.iter().all(|n| !pending.contains_key(n)))
                .map(|(s, _)| s.clone());
            let Some(name) = candidate else {
                for (service, (_, job, _)) in &pending {
                    let waits = job
                        .after
                        .iter()
                        .filter(|n| pending.contains_key(*n))
                        .cloned()
                        .collect::<Vec<_>>();
                    out.failures.insert(
                        service.clone(),
                        format!("dependency cycle · waiting for {}", waits.join(", ")),
                    );
                }
                break;
            };
            let Some((service, job, capacity)) = pending.remove(&name) else {
                break;
            };
            if let Some(dep) = job.after.iter().find(|s| out.failures.contains_key(*s)) {
                out.failures
                    .insert(name, format!("dependency {dep} failed"));
                continue;
            }
            let host = start.key(&service.runs_on);
            let Some(limit) = capacity else {
                out.failures
                    .insert(name, format!("capacity on {host} is unknown"));
                continue;
            };
            let reserved = used.entry(host.to_owned()).or_default();
            let next: [u128; 5] =
                std::array::from_fn(|i| reserved[i] + u128::from(job.resources[i]));
            let mut over = UNITS
                .iter()
                .enumerate()
                .filter(|(i, _)| next[*i] > u128::from(limit[*i]))
                .map(|(i, label)| format!("{label} {} > {}", next[i], limit[i]))
                .collect::<Vec<_>>();
            let channels = start.channels(service);
            for link in &channels {
                let total =
                    traffic.get(link).copied().unwrap_or_default() + u128::from(job.resources[1]);
                let rate = start.links[link];
                if total > u128::from(rate) && (link != host || next[1] <= u128::from(limit[1])) {
                    over.push(format!("shared link {link} · {total} > {rate} kbit/s"));
                }
            }
            if !over.is_empty() {
                out.failures
                    .insert(name, format!("{host} · {}", over.join(", ")));
                continue;
            }
            *reserved = next;
            for link in channels {
                *traffic.entry(link).or_default() += u128::from(job.resources[1]);
            }
            out.order.push((name, service.runs_on.clone()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disconnected_camera_does_not_stop_an_independent_controller() {
        let mut s = SystemRecord::default();
        for (service, runs_on, after, network) in [
            ("Cell", HOST, "", false),
            ("Workspace", HOST, "Cell", false),
            ("Media", HOST, "Workspace", true),
            ("Loop", "drive", "", false),
        ] {
            s.assign(Service {
                service: service.into(),
                runs_on: runs_on.into(),
                needs: vec![],
            })
            .unwrap();
            s.execution.demand.insert(
                service.into(),
                Demand {
                    resources: [2, 30, 1, 3, 2],
                    after: if after.is_empty() {
                        BTreeSet::new()
                    } else {
                        [after.to_owned()].into()
                    },
                    network,
                },
            );
        }
        s.execution.capacity.insert(HOST.into(), [6, 90, 3, 9, 6]);
        s.execution
            .capacity
            .insert("drive".into(), [2, 30, 1, 3, 2]);
        let r = SystemRecord::read(Some(&s.bytes().unwrap())).unwrap();
        let p = r.execution.preview(&r, &Conditions::default());
        assert_eq!(p.totals[HOST].0, [6, 90, 3, 9, 6]);
        assert_eq!(
            p.order.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(),
            ["Cell", "Loop", "Workspace", "Media"]
        );
        let mut c = Conditions {
            offline: true,
            ..Default::default()
        };
        let p = r.execution.preview(&r, &c);
        assert_eq!(p.failures.len(), 1);
        assert!(p.failures.contains_key("Media"));
        c.offline = false;
        c.measured_kbps.insert(HOST.into(), 39);
        let p = r.execution.preview(&r, &c);
        assert!(p.failures["Workspace"].contains("60 > 39"));
        assert!(p.failures["Media"].contains("Workspace"));
        c.down.insert(HOST.into());
        let p = r.execution.preview(&r, &c);
        assert_eq!(p.order, vec![("Loop".to_string(), "drive".to_string())]);
        s.execution
            .demand
            .get_mut("Cell")
            .unwrap()
            .after
            .insert("Media".into());
        let p = s.execution.preview(&s, &Conditions::default());
        assert!(p.failures["Cell"].contains("cycle"));
        assert_eq!(p.order.len(), 1);
    }
}
