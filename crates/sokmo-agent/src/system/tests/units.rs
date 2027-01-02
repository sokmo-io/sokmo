use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Unit {
    pub enabled: bool,
    pub active: bool,
}

impl Machine {
    pub(super) fn unit(&self, name: &str) -> Unit {
        if let Some(unit) = self.units.borrow().get(name) {
            return *unit;
        }
        if name.ends_with("_trial.service") || name.ends_with("-trial.service") {
            return Unit::default();
        }
        let on = match name {
            "app-1-scheduler.timer" | "app-1-hold.socket" => false,
            "app-1-worker@3.service" | "app-1-worker@4.service" => self.four_workers.get(),
            _ => !name.contains("worker@") || name.ends_with("@1.service") || name.ends_with("@2.service"),
        };
        let timed = name.ends_with("-scheduler.service") || name.ends_with("-hold.service");
        Unit {
            enabled: on && !name.ends_with("-artisan.service") && !timed,
            active: on && !self.stopped.borrow().contains(name),
        }
    }

    pub(super) fn site_units(&self, args: &[&str]) -> Option<&'static str> {
        let now = args.contains(&"--now");
        for &name in args.iter().filter(|name| name.starts_with("app-")) {
            let mut unit = self.unit(name);
            let active = match args[0] {
                "is-enabled" => return Some(if unit.enabled { "enabled" } else { "disabled" }),
                "is-active" => return Some(if unit.active { "active" } else { "inactive" }),
                "enable" | "disable" => {
                    unit.enabled = args[0] == "enable";
                    now.then_some(unit.enabled)
                }
                "start" | "restart" | "reload-or-restart" => Some(true),
                "stop" => Some(false),
                _ => continue,
            };
            if let Some(active) = active {
                unit.active = active;
                if let Some(site) = name.strip_suffix("-web.service") {
                    self.web_dependency(site, active);
                }
            }
            self.units.borrow_mut().insert(name.into(), unit);
        }
        None
    }

    fn web_dependency(&self, site: &str, active: bool) {
        // PHP requires the socket. The hold service stops with the web service.
        let other = if active { "web.socket" } else { "hold.service" };
        let name = format!("{site}-{other}");
        if self.files.borrow().contains_key(&format!("/etc/systemd/system/{name}")) {
            let mut unit = self.unit(&name);
            unit.active = active;
            self.units.borrow_mut().insert(name, unit);
        }
    }
}
