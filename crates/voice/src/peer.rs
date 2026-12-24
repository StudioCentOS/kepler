//! Who is at the other end of the socket. The agent must not answer its own questions, also through a program
//! that left its parent (`setsid -f`): systemd keeps that one in the group of the service.

fn read(process: u32, file: &str) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{process}/{file}")).ok()
}

/// Whether two programs are in the same group, and it is the one of this service. Started by hand from a
/// terminal the group is the terminal's, and says nothing.
fn same_service(theirs: &str, ours: &str) -> bool {
    let name = ours.trim().rsplit('/').next().unwrap_or_default();
    name.starts_with("kepler-voice") && theirs.trim() == ours.trim()
}

/// Whether `process` was started by `service`. One that is gone before it could be looked at counts as ours.
pub fn started_by(process: u32, service: u32) -> bool {
    match (read(process, "cgroup"), read(service, "cgroup")) {
        (Some(theirs), Some(ours)) if !same_service(&theirs, &ours) => {}
        _ => return true,
    }
    let mut process = process;
    while process > 1 {
        if process == service {
            return true;
        }
        let parent = read(process, "stat").and_then(|stat| {
            let (_, rest) = stat.rsplit_once(')')?;
            rest.split_whitespace().nth(1)?.parse().ok()
        });
        match parent {
            Some(parent) => process = parent,
            None => return true,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_is_ours_and_a_stranger_is_not() {
        let me = std::process::id();
        let mut child = std::process::Command::new("sleep")
            .arg("5")
            .spawn()
            .unwrap();
        assert!(started_by(child.id(), me));
        assert!(!started_by(me, child.id()));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(started_by(child.id(), me), "gone before it was looked at");
    }

    #[test]
    fn one_that_left_its_parent_is_still_in_the_service() {
        let service = "0::/user.slice/app.slice/kepler-voice.service\n";
        assert!(same_service(service, service));
        assert!(!same_service(
            "0::/user.slice/app.slice/bar.service\n",
            service
        ));
        let terminal = "0::/user.slice/app.slice/terminal.scope\n";
        assert!(!same_service(terminal, terminal));
    }
}
