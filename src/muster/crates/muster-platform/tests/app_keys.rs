//! Device check for ADR 0006: application-directed keys sent through
//! `app_keys::send`, the route every desktop-app key takes, to a process
//! the operator started for the check. Never point it at an app a person is
//! using: it types the keys it is given into that app's focused element.
//!
//! ```sh
//! MUSTER_APP_KEYS_PID=<pid> MUSTER_APP_KEYS_COMMAND=<text in that pid's command line> \
//!   MUSTER_APP_KEYS_ROUTE=<auto|accessibility|process> MUSTER_APP_KEYS=Space,Tab,Backspace \
//!   cargo test -p muster-platform --test app_keys -- --ignored --nocapture
//! ```
//!
//! Before every key it checks that the pid still runs a command line with
//! `MUSTER_APP_KEYS_COMMAND` in it and is not the frontmost app. It fails if
//! a key was not sent by the route the setting names, or moved the input
//! counters and idle time Muster reads (ADR 0006), or if an Accessibility
//! key restarted macOS's own idle timer (`HIDIdleTime`). It prints that
//! timer for the process route, which restarts it (ADR 0006). Run it while
//! nobody uses the Mac. Whether the keys arrived is read back by the target
//! app itself.

#![cfg(target_os = "macos")]

mod app_keys {
    use std::time::{Duration, Instant};

    use muster_agent::local_input::Owner;
    use muster_agent::native_key::{self, Key, Route, Setting};
    use muster_platform::macos::app_keys::{post_access, send};
    use muster_platform::macos::ax::Element;
    use muster_platform::macos::{events, input};

    fn key(name: &str) -> Key {
        match name.trim() {
            "Tab" => Key::Tab,
            "Space" => Key::Space,
            "Left" => Key::Left,
            "Right" => Key::Right,
            "Return" => Key::Return,
            "Backspace" => Key::Backspace,
            other => panic!("unknown key {other}"),
        }
    }

    /// Refuses unless `pid` is still the process the operator named.
    fn still_the_named_process(pid: u32, command: &str) {
        let output = std::process::Command::new("/bin/ps")
            .args(["-o", "command=", "-p", &pid.to_string()])
            .output()
            .expect("ps runs");
        let line = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && line.contains(command),
            "pid {pid} no longer runs a command with {command:?}; nothing more is sent"
        );
        assert_ne!(
            events::foreground_owner(),
            Owner::Process(pid),
            "pid {pid} is the frontmost app; nothing more is sent"
        );
    }

    /// macOS's own idle timer, which the screen saver, display sleep and
    /// auto-lock follow.
    fn system_idle() -> Duration {
        let output = std::process::Command::new("/usr/sbin/ioreg")
            .args(["-c", "IOHIDSystem", "-d", "4"])
            .output()
            .expect("ioreg runs");
        let text = String::from_utf8_lossy(&output.stdout);
        let nanos = text
            .lines()
            .find_map(|line| {
                let (_, value) = line.split_once("\"HIDIdleTime\" = ")?;
                value.trim().parse::<u64>().ok()
            })
            .expect("IOHIDSystem reports HIDIdleTime");
        Duration::from_nanos(nanos)
    }

    #[test]
    #[ignore = "device check: posts keys to the process MUSTER_APP_KEYS_PID names"]
    fn keys_reach_the_named_process_without_moving_local_input() {
        let Ok(pid) = std::env::var("MUSTER_APP_KEYS_PID") else {
            eprintln!("MUSTER_APP_KEYS_PID is not set; nothing was sent");
            return;
        };
        let pid: u32 = pid.parse().expect("MUSTER_APP_KEYS_PID is a pid");
        let command = std::env::var("MUSTER_APP_KEYS_COMMAND")
            .ok()
            .filter(|c| !c.trim().is_empty())
            .expect("MUSTER_APP_KEYS_COMMAND names the process the keys are for");
        let setting = std::env::var("MUSTER_APP_KEYS_ROUTE")
            .ok()
            .map(|s| Setting::parse(&s).expect("a key-route setting"))
            .unwrap_or_default();
        native_key::set_setting(setting);
        let expected = native_key::route(setting, post_access());
        let keys = std::env::var("MUSTER_APP_KEYS").unwrap_or_else(|_| "Space".into());
        let app = Element::application(pid);
        let generation = input::user_input_generation();
        let target = input::target_input_generation(pid);
        let idle = input::user_input_idle();
        let system = system_idle();
        let started = Instant::now();
        for name in keys.split(',') {
            let key = key(name);
            still_the_named_process(pid, &command);
            let result = send(&app, key);
            println!(
                "key={} setting={} result={result:?}",
                key.name(),
                setting.name()
            );
            assert_eq!(
                result,
                Ok(expected),
                "{} was not sent as expected",
                key.name()
            );
            std::thread::sleep(Duration::from_millis(150));
        }
        let elapsed = started.elapsed();
        assert_eq!(
            input::user_input_generation(),
            generation,
            "global input moved"
        );
        assert_eq!(
            input::target_input_generation(pid),
            target,
            "target input moved"
        );
        let system_after = system_idle();
        println!(
            "route={} macOS idle before {system:?}, after {system_after:?}, elapsed {elapsed:?}",
            expected.name()
        );
        if expected == Route::Accessibility {
            assert!(
                system_after + Duration::from_millis(200) >= system + elapsed,
                "an Accessibility key restarted macOS's idle timer"
            );
        }
        // A reading at the cap means "at least this long" (ADR 0017).
        let after = input::user_input_idle();
        let least = (idle + elapsed).min(input::USER_INPUT_IDLE_CAP);
        assert!(
            after + Duration::from_millis(200) >= least,
            "the idle time was reset: before {idle:?}, after {after:?}, elapsed {elapsed:?}"
        );
    }
}
