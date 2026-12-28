// SPDX-License-Identifier: Apache-2.0
//! Which route a request is, by its method and its path, before a byte of its body is read
//! (spec F11, D-F11-39, D-F11-80; F12, `AR-F12-M6-1`).
//!
//! The table is `fire_types`' [`Route::paths`]: every method and path of every route, compared
//! byte for byte. One segment of a path may vary — a job's id — and it is taken as text here;
//! whether a job of that id exists, and for whom, is the job store's to say.

use fire_types::endpoint::{BodyKind, JOB_ID_SEGMENT, Route, RouteMethod};

use crate::limits::Limits;

/// The most characters of a job's id a path is read with. An id is far shorter; a longer
/// segment is no id, and no route.
const JOB_ID_MOST: usize = 64;

/// A request's route, as the server needs to know it before it reads a body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    /// Which route it is.
    pub route: Route,
    /// Its method.
    pub method: RouteMethod,
    /// What its request carries.
    pub body: BodyKind,
    /// The most of a body it reads, in bytes. `None`: it takes no body.
    pub body_bytes: Option<u64>,
    /// The path as the table writes it — a job's id as `{job_id}` — which is what a log may
    /// say. The client's own path is never written anywhere.
    pub template: &'static str,
    /// The job's id, as the path holds it. `None`: the path holds none.
    pub job: Option<String>,
    /// Whether the path is a job's output rather than its document.
    pub content: bool,
}

/// What a method and a path are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Routed {
    /// A route of the table.
    Served(Served),
    /// The path is the table's, and not with this method.
    MethodNotAllowed {
        /// The route.
        route: Route,
        /// The path as the table writes it, for the request log.
        template: &'static str,
        /// The methods the path takes, as an `Allow` header writes them.
        allow: &'static str,
    },
    /// No path of the table: [`RefusalReason::RouteNotServed`](fire_types::endpoint::RefusalReason).
    NotServed,
}

/// The routes this build serves: every one of the table.
const fn served_here(_route: Route) -> bool {
    true
}

/// The job's id in `path`, if `path` is `template` with its one variable segment filled.
fn job_in<'a>(template: &str, path: &'a str) -> Option<&'a str> {
    let (before, after) = template.split_once(JOB_ID_SEGMENT)?;
    let id = path.strip_prefix(before)?.strip_suffix(after)?;
    let fits = !id.is_empty()
        && id.len() <= JOB_ID_MOST
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
    fits.then_some(id)
}

/// Which route `method` and `path` are.
pub(crate) fn route_of(limits: &Limits, method: &str, path: &str) -> Routed {
    let mut allowed: Vec<RouteMethod> = Vec::new();
    let mut found = None;
    for route in Route::ALL.into_iter().filter(|route| served_here(*route)) {
        for row in route.paths() {
            let job = if row.path.contains(JOB_ID_SEGMENT) {
                match job_in(row.path, path) {
                    Some(id) => Some(id),
                    None => continue,
                }
            } else if row.path == path {
                None
            } else {
                continue;
            };
            found.get_or_insert((route, row.path));
            if row.method.as_str() != method {
                allowed.push(row.method);
                continue;
            }
            let body_bytes = match row.body {
                BodyKind::Json => Some(limits.max_body_bytes),
                BodyKind::Multipart => Some(limits.max_upload_bytes),
                BodyKind::None | BodyKind::Upgrade => None,
            };
            return Routed::Served(Served {
                route,
                method: row.method,
                body: row.body,
                body_bytes,
                template: row.path,
                job: job.map(str::to_owned),
                content: row.path == crate::shape::JOB_CONTENT_PATH,
            });
        }
    }
    match found {
        Some((route, template)) => Routed::MethodNotAllowed {
            route,
            template,
            allow: match allowed.as_slice() {
                [one] => one.as_str(),
                // A job's path: read it, or remove it.
                _ => "GET, DELETE",
            },
        },
        None => Routed::NotServed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(method: &str, path: &str) -> Routed {
        route_of(&Limits::default(), method, path)
    }

    #[test]
    fn every_route_of_the_table_is_found_by_its_method_and_path() {
        for route in Route::ALL.into_iter().filter(|route| served_here(*route)) {
            for row in route.paths() {
                let path = row
                    .path
                    .replace(JOB_ID_SEGMENT, "job_01JD3W5N8Q0000000000000009");
                let Routed::Served(served) = of(row.method.as_str(), &path) else {
                    panic!("{} {path} is not served", row.method.as_str());
                };
                assert_eq!((served.route, served.method), (route, row.method));
                assert_eq!(served.template, row.path);
                assert_eq!(served.body, row.body);
                assert_eq!(served.job.is_some(), row.path.contains(JOB_ID_SEGMENT));
            }
        }
    }

    #[test]
    fn a_body_is_bounded_by_its_kind() {
        let limits = Limits::default();
        let bound = |method, path| match of(method, path) {
            Routed::Served(served) => served.body_bytes,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            bound("POST", "/v1/chat/completions"),
            Some(limits.max_body_bytes)
        );
        assert_eq!(
            bound("POST", "/v1/audio/transcriptions"),
            Some(limits.max_upload_bytes)
        );
        assert_eq!(bound("GET", "/v1/models"), None);
        assert_eq!(bound("DELETE", "/v1/videos/job_1"), None);
    }

    #[test]
    fn a_job_path_is_routed_by_its_id() {
        let Routed::Served(read) = of("GET", "/v1/videos/job_01JD3W5N8Q0000000000000009/content")
        else {
            panic!("not served");
        };
        assert_eq!(read.route, Route::Videos);
        assert_eq!(read.template, "/v1/videos/{job_id}/content");
        assert_eq!(read.job.as_deref(), Some("job_01JD3W5N8Q0000000000000009"));
        // A segment that is no id, or more than one segment, is not the table's.
        for path in [
            "/v1/videos/",
            "/v1/videos/a/b",
            "/v1/videos/a.b",
            "/v1/videos/%2e%2e",
            &format!("/v1/videos/{}", "a".repeat(65)),
        ] {
            assert_eq!(of("GET", path), Routed::NotServed, "{path}");
        }
    }

    #[test]
    fn a_path_of_the_table_with_another_method_says_which_it_takes() {
        assert_eq!(
            of("GET", "/v1/chat/completions"),
            Routed::MethodNotAllowed {
                route: Route::Chat,
                template: "/v1/chat/completions",
                allow: "POST"
            }
        );
        assert_eq!(
            of("POST", "/v1/videos/job_1"),
            Routed::MethodNotAllowed {
                route: Route::Videos,
                template: "/v1/videos/{job_id}",
                allow: "GET, DELETE"
            }
        );
        // Compared byte for byte: no other case, no trailing slash.
        for path in ["/v1/Models", "/v1/models/", "/v1/realtime/", "/v1/chat"] {
            assert_eq!(of("GET", path), Routed::NotServed, "{path}");
        }
    }
}
