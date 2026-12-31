use super::*;
use fiote::provider::PlanWindow;
use serde_json::{Value, json};
use std::sync::Mutex as SyncMutex;

#[derive(Clone, Serialize, Deserialize)]
struct Window {
    #[serde(flatten)]
    report: PlanWindow,
    at: u64,
    samples: Vec<(u64, f64)>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Data {
    history: bool,
    accounts: HashMap<String, Vec<Window>>,
}

impl Data {
    fn record(&mut self, account: &str, report: PlanWindow, now: u64) -> bool {
        if !report.valid()
            || report.reset_at <= now
            || report.reset_at - now > report.window_minutes * 60 + 60
        {
            return false;
        }
        let windows = self.accounts.entry(account.into()).or_default();
        windows.retain(|w| w.report.reset_at > now);
        let index = windows
            .iter()
            .position(|w| w.report.window_minutes == report.window_minutes);
        let window = match index {
            Some(i) => &mut windows[i],
            None => {
                if windows.len() >= 4 {
                    return false;
                }
                windows.push(Window {
                    report,
                    at: 0,
                    samples: Vec::new(),
                });
                windows.last_mut().unwrap()
            }
        };
        if window.report.reset_at != report.reset_at {
            window.samples.clear();
        }
        window.at = now;
        window.report = report;
        if !self.history {
            return false;
        }
        let bucket =
            |time: u64| report.reset_at.saturating_sub(time) * 120 / (report.window_minutes * 60);
        if window
            .samples
            .last()
            .is_some_and(|(t, _)| bucket(*t) == bucket(now))
        {
            return false;
        }
        window.samples.push((now, 100. - report.used_percent));
        if window.samples.len() > 121 {
            window.samples.remove(0);
        }
        true
    }
}

pub(super) struct Plans {
    path: PathBuf,
    data: SyncMutex<Data>,
    file: SyncMutex<()>,
}

impl Plans {
    pub fn open(directory: &Path) -> Self {
        let path = directory.join("plan-usage.json");
        let mut data: Data = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let now = nucleus::operation::now_ms() / 1000;
        data.accounts.retain(|_, windows| {
            windows.retain(|w| w.report.valid() && w.report.reset_at > now);
            !windows.is_empty()
        });
        Self {
            path,
            data: SyncMutex::new(data),
            file: SyncMutex::new(()),
        }
    }

    pub fn usage(&self, slot: &str) -> Value {
        let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let key = nucleus::fact::sha256_hex(slot.as_bytes());
        json!({"history":data.history, "windows":data.accounts.get(&key)})
    }

    fn flush(&self) -> Result<(), String> {
        let _file = self
            .file
            .lock()
            .map_err(|_| "Plan history is unavailable.")?;
        let snapshot = {
            let data = self
                .data
                .lock()
                .map_err(|_| "Plan history is unavailable.")?;
            if !data.history {
                return Ok(());
            }
            data.clone()
        };
        save(&self.path, &snapshot)
    }

    fn history(&self, enabled: bool) -> Result<(), String> {
        let _file = self
            .file
            .lock()
            .map_err(|_| "Plan history is unavailable.")?;
        let mut data = self
            .data
            .lock()
            .map_err(|_| "Plan history is unavailable.")?;
        if data.history == enabled {
            return Ok(());
        }
        if enabled {
            data.history = true;
            for window in data.accounts.values_mut().flatten() {
                window
                    .samples
                    .push((window.at, 100. - window.report.used_percent));
            }
            let snapshot = data.clone();
            drop(data);
            if let Err(error) = save(&self.path, &snapshot) {
                let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
                data.history = false;
                for window in data.accounts.values_mut().flatten() {
                    window.samples.clear();
                }
                return Err(error);
            }
        } else {
            match std::fs::remove_file(&self.path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
                _ => {}
            }
            data.history = false;
            for window in data.accounts.values_mut().flatten() {
                window.samples.clear();
            }
        }
        Ok(())
    }
}

pub(super) struct Meter {
    plans: Arc<Plans>,
    key: String,
    changes: Changes,
    revision: Arc<AtomicU64>,
}

impl Meter {
    pub fn record(&self, report: PlanWindow) {
        let now = nucleus::operation::now_ms() / 1000;
        let write = self
            .plans
            .data
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record(&self.key, report, now);
        self.revision.fetch_add(1, Ordering::Release);
        self.changes.bump();
        if write {
            let plans = self.plans.clone();
            tokio::task::spawn_blocking(move || {
                if let Err(error) = plans.flush() {
                    tracing::warn!(%error, "Could not save local plan history");
                }
            });
        }
    }
}

impl Host {
    pub(super) fn meter(&self, slot: &str) -> Meter {
        Meter {
            plans: self.plans.clone(),
            key: nucleus::fact::sha256_hex(slot.as_bytes()),
            changes: self.changes.clone(),
            revision: self.revision.clone(),
        }
    }

    pub fn set_plan_history(&self, enabled: bool) -> Result<(), String> {
        self.plans.history(enabled)?;
        self.revision.fetch_add(1, Ordering::Release);
        self.changes.bump();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_in_history_is_bucketed_local_and_cleared_on_reset_and_disable() {
        let root = tempfile::tempdir().unwrap();
        let plans = Plans::open(root.path());
        let key = nucleus::fact::sha256_hex(b"one");
        let now = nucleus::operation::now_ms() / 1000;
        let mut window = PlanWindow {
            window_minutes: 300,
            reset_at: now + 18000,
            used_percent: 15.,
            remaining_tokens: None,
        };
        let add = |w, t| plans.data.lock().unwrap().record(&key, w, t);
        assert!(!add(window, now));
        assert!(!plans.path.exists());
        assert_eq!(plans.usage("one")["windows"][0]["samples"], json!([]));
        assert_eq!(plans.usage("two")["windows"], Value::Null);
        plans.history(true).unwrap();
        for second in 1..18000 {
            add(window, now + second);
        }
        assert_eq!(
            plans.usage("one")["windows"][0]["samples"]
                .as_array()
                .unwrap()
                .len(),
            121
        );
        plans.flush().unwrap();
        let reopened = Plans::open(root.path());
        assert_eq!(plans.usage("one"), reopened.usage("one"));
        window.reset_at += 18000;
        assert!(add(window, now + 18000));
        assert_eq!(
            plans.usage("one")["windows"][0]["samples"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        plans.history(false).unwrap();
        plans.flush().unwrap();
        assert!(!plans.path.exists());
        assert_eq!(plans.usage("one")["windows"][0]["samples"], json!([]));
    }
}
