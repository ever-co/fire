// SPDX-License-Identifier: Apache-2.0
//! Whether an install the probe found answers (spec F02, D-F02-73).
//!
//! The probe has no network client (Q-F02-9): it finds an install and says the address its
//! scan specification's `liveness` names, on the loopback address only. Its caller — `fire
//! probe` and the setup run — asks that address **once**, with the specification's method and
//! path, a short limit and no redirect followed, and writes `running`: `true` for any answer
//! below 500, `false` for no connection or an answer of 500 or more. An install whose address is
//! not on the loopback address is never asked, and `running` stays absent.

use std::time::Duration;

use fire_net::loopback::{self, LoopbackHost, LoopbackLimits, LoopbackMethod, LoopbackRequest};
use fire_types::facts::UnknownFact;
use fire_types::{EngineInventory, ScanSpec};

/// The bounds of the one request: two seconds in all, and a small body, which is not read for
/// anything but its status.
pub const LIMITS: LoopbackLimits = LoopbackLimits {
    connect: Duration::from_secs(2),
    total: Duration::from_secs(2),
    body_bytes: 64 * 1024,
};

/// Which installs were asked, and which of them answered (spec F03, D-F03-51): an install
/// never asked — no liveness, or an address of another host — is in neither list, so that
/// "not asked" and "asked, and no answer" stay two facts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// The ids of the installs a request was sent to.
    pub asked: Vec<fire_types::KbRef>,
    /// The ids of those that answered, a subset of `asked`.
    pub answering: Vec<fire_types::KbRef>,
}

/// Asks each install of a profile's `engines` that `scan` gives a liveness whether it answers,
/// writes `running`, and takes the probe's note that `running` is not known out of its `unknown`
/// (spec F02, D-F02-73). An install's probes are tried in order, each once, and the first that
/// answers wins: its address is written as the install's `endpoint`, the one an external
/// instance is registered at (`KR-S5-3`; F10, D-F10-130). Answers which were asked and which of
/// them answered, for `found.answering` (spec F03, D-F03-51). Override variables are read from
/// the process's environment.
pub fn ask_each(
    engines: &mut [EngineInventory],
    unknown: &mut Vec<UnknownFact>,
    scan: &ScanSpec,
    limits: &LoopbackLimits,
) -> Asked {
    ask_each_with(engines, unknown, scan, limits, &|name| {
        std::env::var_os(name)
    })
}

/// [`ask_each`], reading override variables through `env`.
pub fn ask_each_with(
    engines: &mut [EngineInventory],
    unknown: &mut Vec<UnknownFact>,
    scan: &ScanSpec,
    limits: &LoopbackLimits,
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Asked {
    let mut asked = Vec::new();
    let mut asked_ids = Vec::new();
    for (index, engine) in engines.iter_mut().enumerate() {
        let Some(spec) = scan.engines.iter().find(|spec| spec.id == engine.id) else {
            continue;
        };
        if spec.liveness.is_empty() || !engine.installed {
            continue;
        }
        // The first probe is asked where the probe said the install answers: its `endpoint`.
        // None there, or another host's, and nothing of the install is asked: an override
        // that names another host names it for every probe.
        let Some(first) = engine
            .endpoint
            .clone()
            .filter(|at| loopback_socket(at).is_some())
        else {
            continue;
        };
        let mut asked_one = false;
        let mut answered_at = None;
        for (at, liveness) in spec.liveness.iter().enumerate() {
            let address = if at == 0 {
                first.clone()
            } else {
                match spec.liveness_address(liveness.port, env) {
                    Ok(address) => address,
                    Err(_) => continue,
                }
            };
            // The host the address names, with its port: an override's loopback host is the one
            // asked, never 127.0.0.1 in its place.
            let Some((host, port)) = loopback_socket(&address) else {
                continue;
            };
            let method = match liveness.method.to_ascii_uppercase().as_str() {
                "GET" => LoopbackMethod::Get,
                "HEAD" => LoopbackMethod::Head,
                // A specification that would change something to ask is not asked.
                _ => continue,
            };
            let request = LoopbackRequest {
                method,
                path: &liveness.path,
                bearer: None,
                content_type: None,
                accept: None,
                body: &[],
            };
            asked_one = true;
            if matches!(
                loopback::ask_at(host, port, &request, limits),
                Ok(answer) if answer.status < 500
            ) {
                answered_at = Some(address);
                break;
            }
        }
        if !asked_one {
            continue;
        }
        engine.running = Some(answered_at.is_some());
        if let Some(address) = answered_at {
            engine.endpoint = Some(address);
        }
        asked.push(format!("engines[{index}].running"));
        asked_ids.push(engine.id.clone());
    }
    unknown.retain(|fact| !asked.contains(&fact.fact));
    let answering = engines
        .iter()
        .filter(|engine| engine.running == Some(true) && asked_ids.contains(&engine.id))
        .map(|engine| engine.id.clone())
        .collect();
    Asked {
        asked: asked_ids,
        answering,
    }
}

/// The loopback host and the port of an address (`127.0.0.2:8080`, `[::1]:8080`), which is where
/// the request goes; `None` for an address of any other host.
fn loopback_socket(address: &str) -> Option<(LoopbackHost, u16)> {
    let socket: std::net::SocketAddr = address.parse().ok()?;
    Some((LoopbackHost::new(socket.ip())?, socket.port()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpListener};

    use fire_types::facts::UnknownReason;
    use fire_types::inventory::LivenessSpec;
    use fire_types::{EngineInventory, EngineManagedBy, EngineScanSpec, KbRef};

    use super::*;

    /// A server on a loopback port that answers one request with `status`.
    fn answering(status: u16) -> u16 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0_u8; 1024];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .as_bytes(),
                );
            }
        });
        port
    }

    fn closed() -> u16 {
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn profile(endpoints: &[Option<String>]) -> (Vec<EngineInventory>, Vec<UnknownFact>) {
        let mut engines = Vec::new();
        let mut unknown = Vec::new();
        for (index, endpoint) in endpoints.iter().enumerate() {
            engines.push(EngineInventory {
                id: KbRef::from(format!("scan.example-{index}").as_str()),
                label: None,
                installed: true,
                running: None,
                version: None,
                endpoint: endpoint.clone(),
                path: Some("~/Programs/Example".to_owned()),
                managed_by: EngineManagedBy::Other,
                sources: fire_types::Provenance::new(),
            });
            unknown.push(UnknownFact::new(
                format!("engines[{index}].running"),
                UnknownReason::NotImplementedOnPlatform,
            ));
        }
        (engines, unknown)
    }

    fn scan(count: usize) -> ScanSpec {
        ScanSpec {
            engines: (0..count)
                .map(|index| {
                    let mut spec = EngineScanSpec::new(&format!("scan.example-{index}"), &[]);
                    spec.liveness = vec![LivenessSpec {
                        port: 1,
                        method: "GET".to_owned(),
                        path: "/api/version".to_owned(),
                    }];
                    spec
                })
                .collect(),
            ..ScanSpec::default()
        }
    }

    /// A-F02-73 (D-F02-73): one request each — an answer is `running: true`, a closed port and an
    /// answer of 500 `false`; an address of another host is never asked and stays unknown.
    #[test]
    fn each_install_is_asked_once_on_the_loopback_address_and_no_other() {
        let (mut engines, mut unknown) = profile(&[
            Some(format!("127.0.0.1:{}", answering(200))),
            Some(format!("127.0.0.1:{}", closed())),
            Some(format!("127.0.0.1:{}", answering(503))),
            None,
            Some("192.0.2.10:11434".to_owned()),
        ]);
        let liveness = ask_each(&mut engines, &mut unknown, &scan(5), &LIMITS);
        assert_eq!(liveness.answering, vec![KbRef::from("scan.example-0")]);
        // The one with no address and the one of another host were not asked.
        assert_eq!(
            liveness.asked,
            vec![
                KbRef::from("scan.example-0"),
                KbRef::from("scan.example-1"),
                KbRef::from("scan.example-2"),
            ]
        );
        let running: Vec<Option<bool>> = engines.iter().map(|engine| engine.running).collect();
        assert_eq!(
            running,
            vec![Some(true), Some(false), Some(false), None, None]
        );
        let left: Vec<&str> = unknown.iter().map(|fact| fact.fact.as_str()).collect();
        assert_eq!(left, vec!["engines[3].running", "engines[4].running"]);
    }

    /// `KR-S5-3`: an install's probes are tried in order, and the first that answers wins: its
    /// address becomes the install's `endpoint`, where an external instance is registered. When
    /// none answers, it is `running: false` at the address the probe wrote, the first one's.
    #[test]
    fn a_list_of_probes_is_tried_in_order_and_the_one_that_answered_is_written() {
        let (first, second) = (closed(), answering(200));
        let probe = |port: u16| LivenessSpec {
            port,
            method: "GET".to_owned(),
            path: "/health".to_owned(),
        };
        let mut moved = EngineScanSpec::new("scan.example-0", &[]);
        moved.liveness = vec![probe(first), probe(second)];
        let mut silent = EngineScanSpec::new("scan.example-1", &[]);
        silent.liveness = vec![probe(closed()), probe(closed())];
        let scan = ScanSpec {
            engines: vec![moved, silent],
            ..ScanSpec::default()
        };
        let first_address = format!("127.0.0.1:{first}");
        let silent_address = format!("127.0.0.1:{}", scan.engines[1].liveness[0].port);
        let (mut engines, mut unknown) =
            profile(&[Some(first_address), Some(silent_address.clone())]);
        let liveness = ask_each_with(&mut engines, &mut unknown, &scan, &LIMITS, &|_| None);
        assert_eq!(liveness.answering, vec![KbRef::from("scan.example-0")]);
        assert_eq!(liveness.asked.len(), 2);
        assert_eq!(engines[0].running, Some(true));
        assert_eq!(
            engines[0].endpoint,
            Some(format!("127.0.0.1:{second}")),
            "the address that answered is the install's"
        );
        assert_eq!(engines[1].running, Some(false));
        assert_eq!(engines[1].endpoint, Some(silent_address));

        // An override naming a loopback address is asked with every probe's request, at that
        // address; one naming another host is never asked.
        let override_at = answering(200);
        let mut overridden = EngineScanSpec::new("scan.example-0", &[]);
        overridden.env_overrides = vec!["EXAMPLE_HOST".to_owned()];
        overridden.liveness = vec![probe(first), probe(closed())];
        let scan = ScanSpec {
            engines: vec![overridden],
            ..ScanSpec::default()
        };
        let set = format!("127.0.0.1:{override_at}");
        // The probe writes the override's address as the endpoint.
        let (mut engines, mut unknown) = profile(&[Some(set.clone())]);
        let liveness = ask_each_with(&mut engines, &mut unknown, &scan, &LIMITS, &|_| {
            Some(set.clone().into())
        });
        assert_eq!(liveness.answering, vec![KbRef::from("scan.example-0")]);
        assert_eq!(engines[0].endpoint, Some(set));
        let (mut engines, mut unknown) = profile(&[None]);
        let liveness = ask_each_with(&mut engines, &mut unknown, &scan, &LIMITS, &|_| {
            Some("192.0.2.10:11434".into())
        });
        assert!(liveness.asked.is_empty(), "another host is never asked");
        assert_eq!(engines[0].running, None);
    }

    /// Answers every request with `status`, and counts them.
    fn counting(
        listener: TcpListener,
        status: u16,
    ) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = std::sync::Arc::clone(&count);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut request = [0_u8; 1024];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .as_bytes(),
                );
            }
        });
        count
    }

    /// An override naming another loopback address is that host's to answer. Every probe goes to
    /// it, and nothing to `127.0.0.1` on the same port, whose answer would say otherwise.
    #[test]
    fn an_overrides_loopback_host_is_the_one_asked_and_never_127_0_0_1() {
        let local = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = local.local_addr().unwrap().port();
        let other_host = Ipv4Addr::new(127, 0, 0, 2);
        // A system that routes 127.0.0.1 alone (macOS, with no alias set) cannot hold the second
        // listener, and has nothing to tell apart.
        let Ok(other) = TcpListener::bind((other_host, port)) else {
            return;
        };
        let to_local = counting(local, 200);
        let to_other = counting(other, 503);
        let probe = || LivenessSpec {
            port,
            method: "GET".to_owned(),
            path: "/health".to_owned(),
        };
        let mut spec = EngineScanSpec::new("scan.example-0", &[]);
        spec.env_overrides = vec!["EXAMPLE_HOST".to_owned()];
        spec.liveness = vec![probe(), probe()];
        let scan = ScanSpec {
            engines: vec![spec],
            ..ScanSpec::default()
        };
        let set = format!("{other_host}:{port}");
        let (mut engines, mut unknown) = profile(&[Some(set.clone())]);
        let liveness = ask_each_with(&mut engines, &mut unknown, &scan, &LIMITS, &|_| {
            Some(set.clone().into())
        });
        assert_eq!(
            to_local.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "nothing goes to 127.0.0.1"
        );
        assert_eq!(
            to_other.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "both probes go to the override's host"
        );
        assert_eq!(engines[0].running, Some(false), "its 503 is the answer");
        assert_eq!(engines[0].endpoint, Some(set));
        assert_eq!(liveness.asked, vec![KbRef::from("scan.example-0")]);
        assert_eq!(liveness.answering, Vec::<KbRef>::new());
    }
}
