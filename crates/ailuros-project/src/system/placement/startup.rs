//! Resolve physical host aliases, boot prerequisites and shared links
//! before allocating per-service reservations.
use super::*;

pub(super) struct Startup<'a> {
    host: Option<&'a str>,
    pub down: BTreeSet<String>,
    pub links: BTreeMap<String, u64>,
    pub boot: BTreeMap<String, String>,
}
impl<'a> Startup<'a> {
    pub fn new(system: &'a SystemRecord, conditions: &Conditions) -> Self {
        let hosts: BTreeSet<_> = system
            .parts
            .iter()
            .filter(|p| p.kind == PartKind::Host)
            .map(|p| p.placement.as_str())
            .chain(
                system
                    .sockets
                    .iter()
                    .filter(|s| s.capabilities.contains("host"))
                    .map(|s| s.placement.as_str()),
            )
            .filter(|name| *name != HOST)
            .collect();
        let mut state = Self {
            host: hosts.first().copied().filter(|_| hosts.len() == 1),
            down: conditions.down.clone(),
            links: BTreeMap::new(),
            boot: BTreeMap::new(),
        };
        if hosts.len() > 1 && !system.sockets.iter().any(|s| s.placement == HOST) {
            state.down.insert(HOST.to_owned());
            state
                .boot
                .insert(HOST.to_owned(), "choose a specific host placement".into());
        }
        for (name, &rate) in &conditions.measured_kbps {
            let key = state.key(name).to_owned();
            state
                .links
                .entry(key)
                .and_modify(|v| *v = (*v).min(rate))
                .or_insert(rate);
        }
        state.mirror_host();
        let described: BTreeSet<_> = system
            .parts
            .iter()
            .map(|p| state.key(&p.placement))
            .collect();
        let mut ready = BTreeSet::new();
        if !described.contains(HOST) && !state.down.contains(HOST) {
            ready.insert(HOST);
        }
        for socket in &system.sockets {
            let key = state.key(&socket.placement);
            if !described.contains(key) && !state.down.contains(&socket.placement) {
                ready.insert(key);
            }
        }
        for part in &system.parts {
            if conditions.offline && part.kind == PartKind::NetworkAdapter {
                state.down.insert(part.placement.clone());
            }
        }
        state.mirror_host();
        // Only boot a part after all its declared prerequisites are
        // available. A cycle has no first member and stays unavailable.
        loop {
            let before = ready.len();
            for part in &system.parts {
                if !state.down.contains(&part.placement)
                    && part
                        .boot
                        .iter()
                        .all(|p| p == OWN_FIRMWARE || ready.contains(state.key(p)))
                {
                    ready.insert(state.key(&part.placement));
                }
            }
            if ready.len() == before {
                break;
            }
        }
        for part in &system.parts {
            if !ready.contains(state.key(&part.placement)) {
                state.down.insert(part.placement.clone());
                if let Some(missing) = part
                    .boot
                    .iter()
                    .find(|p| *p != OWN_FIRMWARE && !ready.contains(state.key(p)))
                {
                    let key = state.key(&part.placement).to_owned();
                    state.boot.insert(
                        key,
                        format!("{} waits for {missing} at boot", part.placement),
                    );
                }
            }
        }
        state.mirror_host();
        // A controller with its own supply can stay up after host loss
        // only when its boot media and other dependencies stay up too.
        if state.down.contains(HOST) {
            loop {
                let before = state.down.len();
                for part in &system.parts {
                    if (part.kind != PartKind::Host && part.keeps_running != Some(true))
                        || part
                            .boot
                            .iter()
                            .any(|p| p != OWN_FIRMWARE && state.down.contains(p))
                    {
                        state.down.insert(part.placement.clone());
                    }
                }
                if before == state.down.len() {
                    break;
                }
            }
        }
        state
    }

    fn mirror_host(&mut self) {
        if let Some(host) = self.host
            && (self.down.contains(host) || self.down.contains(HOST))
        {
            self.down.insert(host.to_owned());
            self.down.insert(HOST.into());
        }
    }
    pub fn key<'b>(&self, name: &'b str) -> &'b str {
        if self.host == Some(name) { HOST } else { name }
    }
    pub fn channels(&self, service: &Service) -> BTreeSet<String> {
        std::iter::once(&service.runs_on)
            .chain(&service.needs)
            .map(|p| self.key(p))
            .filter(|p| self.links.contains_key(*p))
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_host_budget_and_one_camera_link_survive_aliases_and_boot_failures() {
        let mut system = SystemRecord::default();
        let part = |placement: &str, kind, boot: &str, independent| Part {
            placement: placement.into(),
            kind,
            architecture: None,
            memory_bytes: Some(4 * 1024 * 1024),
            boot: vec![boot.into()],
            storage_bytes: None,
            drivers: vec![],
            links: vec![],
            keeps_running: Some(independent),
            source: "fixture".into(),
        };
        system.parts = vec![
            part("cpu", PartKind::Host, "disk", false),
            part("disk", PartKind::RemovableStorage, OWN_FIRMWARE, false),
            part("eye", PartKind::SensorHead, OWN_FIRMWARE, false),
            part("motor", PartKind::DriveController, OWN_FIRMWARE, true),
        ];
        for (name, host) in [("Capture", HOST), ("Monitor", "cpu"), ("Loop", "motor")] {
            system
                .assign(Service {
                    service: name.into(),
                    runs_on: host.into(),
                    needs: if host == "motor" {
                        vec![]
                    } else {
                        vec!["eye".into(), "eye".into()]
                    },
                })
                .unwrap();
            system.execution.demand.insert(
                name.into(),
                Demand {
                    resources: [2, 60, 1, 1, 1],
                    after: BTreeSet::new(),
                    network: false,
                },
            );
            system
                .execution
                .capacity
                .insert(host.into(), [10, 500, 10, 10, 10]);
        }
        let mut measured = Conditions::default();
        measured.measured_kbps.insert("eye".into(), 100);
        let first = system.execution.preview(&system, &measured);
        assert_eq!(first.links["eye"], (120, 100));
        assert_eq!(first.totals[HOST].0[0], 4);
        assert_eq!(first.totals[HOST].1.unwrap()[0], 4);
        assert!(first.failures["Monitor"].contains("120 > 100"));
        system
            .execution
            .demand
            .get_mut("Monitor")
            .unwrap()
            .resources[0] = 3;
        measured.measured_kbps.insert("eye".into(), 200);
        let exhausted = system.execution.preview(&system, &measured);
        assert!(exhausted.failures["Monitor"].contains("5 > 4"));
        for missing in ["disk", "cpu", HOST] {
            measured.down = BTreeSet::from([missing.into()]);
            let offline = system.execution.preview(&system, &measured);
            assert_eq!(offline.order, [("Loop".into(), "motor".into())]);
        }
        measured.down.clear();
        system.parts[1].boot = vec!["cpu".into()];
        let cycle = system.execution.preview(&system, &measured);
        assert!(cycle.failures["Capture"].contains("disk"));
        assert_eq!(cycle.order, [("Loop".into(), "motor".into())]);
    }
}
