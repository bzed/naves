// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `naves osm fetch`: the query, the Overpass answer and the extract a fetch writes, plus the import it starts.
//! No test touches the network: the answer comes from a server on this machine.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point"
)]

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use naves_core::landcover::GeoWindow;
use naves_core::osmcopy::load_copy;
use naves_core::project::Project;
use naves_export::osm_fetch::{
    OVERPASS_PBF, OsmFetchError, fetch_osm, osm_from_overpass_json, overpass_query,
};
use naves_formats::osm::MemberType;

/// A box in degrees.
fn window(south: f64, west: f64, north: f64, east: f64) -> GeoWindow {
    GeoWindow {
        south,
        west,
        north,
        east,
    }
}

/// A seed of the fuzz target of this parser: `fuzz/corpus/osm_overpass_json/<name>`.
fn seed(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fuzz/corpus/osm_overpass_json")
        .join(name)
}

/// The seed as the reader the parser takes.
fn seed_reader(name: &str) -> std::fs::File {
    std::fs::File::open(seed(name)).unwrap()
}

/// The example project of the spike: Berchtesgaden, 16 km of real ground, half a map metre per metre.
fn example_project() -> Project {
    let mut p = Project::new("T", 47.571_769, 12.946_451, 16384.0);
    p.scale.horizontal = 0.5;
    p
}

#[test]
fn the_query_names_the_window() {
    assert_eq!(
        overpass_query(&window(47.5, 12.9, 47.6, 13.0)),
        "[out:json][timeout:600][maxsize:1073741824];\
         (nwr(47.5000000,12.9000000,47.6000000,13.0000000););(._;>;);out body;"
    );
}

#[test]
fn the_query_rounds_the_corners_outwards() {
    // seven decimals is what the query writes; an edge beyond them must not fall out of the answer
    let query = overpass_query(&window(
        47.500_000_01,
        12.900_000_01,
        47.599_999_99,
        12.999_999_99,
    ));
    assert!(
        query.contains("(nwr(47.5000000,12.9000000,47.6000000,13.0000000);)"),
        "{query}"
    );
}

#[test]
fn overpass_json_becomes_osm_data() {
    let (data, skipped) = osm_from_overpass_json(seed_reader("valid")).unwrap();
    assert_eq!(skipped, 0);
    let node = data.nodes.get(&1001).expect("the node with tags");
    assert!((node.lat - 47.57).abs() < 1e-9 && (node.lon - 12.94).abs() < 1e-9);
    assert_eq!(node.tags.get("amenity").map(String::as_str), Some("bench"));
    assert_eq!(data.nodes.len(), 4);
    let way = data.ways.get(&2001).expect("the water way");
    assert_eq!(way.nodes, vec![1001, 1002, 1003, 1004, 1001]);
    assert_eq!(way.tags.get("natural").map(String::as_str), Some("water"));
    let relation = data.relations.get(&3001).expect("the multipolygon");
    assert_eq!(relation.members.len(), 1);
    let member = &relation.members[0];
    assert_eq!(member.kind, MemberType::Way);
    assert_eq!(member.id, 2001);
    assert_eq!(member.role, "outer");
    assert_eq!(
        relation.tags.get("type").map(String::as_str),
        Some("multipolygon")
    );
}

#[test]
fn bad_elements_are_skipped_not_fatal() {
    let (data, skipped) = osm_from_overpass_json(seed_reader("bad_elements")).unwrap();
    // one node without an id, a node without lat, a node without lon, an `area` element, a relation member of
    // unknown type and one without a reference
    assert_eq!(skipped, 6);
    assert_eq!(data.nodes.keys().copied().collect::<Vec<_>>(), vec![4]);
    assert!(data.nodes.contains_key(&4));
    let relation = data.relations.get(&8).expect("the relation is kept");
    assert_eq!(relation.members.len(), 1, "only its usable member stays");
    assert_eq!(relation.members[0].kind, MemberType::Way);
    assert_eq!(relation.members[0].id, 6);
    assert_eq!(relation.members[0].role, "outer");
}

#[test]
fn an_element_without_tags_has_none() {
    let (data, _) = osm_from_overpass_json(seed_reader("valid")).unwrap();
    assert!(data.nodes.get(&1002).expect("the node").tags.is_empty());
}

#[test]
fn an_answer_that_is_not_json_is_refused() {
    let error = osm_from_overpass_json(seed_reader("truncated")).unwrap_err();
    assert!(matches!(error, OsmFetchError::Json(_)), "{error}");
}

#[test]
fn an_answer_with_a_remark_is_refused() {
    // Overpass answers a query that timed out with what it has so far and a remark: the data covers less than
    // what was asked for, which nothing later can tell
    let error = osm_from_overpass_json(seed_reader("remark")).unwrap_err();
    let text = error.to_string();
    assert!(text.contains("Query timed out"), "{text}");
}

/// A server on this machine that answers every request with `body`.
struct Server {
    base: String,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn serve(body: &[u8]) -> Server {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        let body = body.to_vec();
        std::thread::spawn(move || {
            use std::io::Write;
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let request = read_request(&mut stream);
                recorded.lock().unwrap().push(request);
                let header = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).unwrap();
                // the client may have stopped reading already
                let _ = stream.write_all(&body);
            }
        });
        Server {
            base: format!("http://{addr}"),
            seen,
        }
    }

    /// The endpoint the fetch is pointed at.
    fn endpoint(&self) -> String {
        format!("{}/api/interpreter", self.base)
    }

    fn requests(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

/// One whole request (head and body) from `stream`.
fn read_request(stream: &mut std::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 4096];
    let mut head_end = None;
    while head_end.is_none() {
        let Ok(n) = stream.read(&mut chunk) else {
            break;
        };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        head_end = buf
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|at| at + 4);
    }
    let Some(end) = head_end else {
        return String::from_utf8_lossy(&buf).into_owned();
    };
    let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    while buf.len() < end + length {
        let Ok(n) = stream.read(&mut chunk) else {
            break;
        };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// A project saved in a fresh folder, without any OSM extract listed.
fn project_dir() -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    let project = example_project();
    project.save(dir.path()).unwrap();
    (dir, project)
}

#[test]
fn fetch_lists_and_imports() {
    let (dir, project) = project_dir();
    let server = Server::serve(&std::fs::read(seed("valid")).unwrap());
    let lines = Mutex::new(Vec::new());
    let file = fetch_osm(dir.path(), &project, &server.endpoint(), &|line| {
        lines.lock().unwrap().push(line.to_string());
    })
    .unwrap();

    assert_eq!(file, PathBuf::from(OVERPASS_PBF));
    assert!(dir.path().join(OVERPASS_PBF).is_file(), "the extract");
    // the query went as the form field `data`, to the endpoint
    let requests = server.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    let request = &requests[0];
    assert!(request.starts_with("POST /api/interpreter "), "{request}");
    assert!(
        request.contains("application/x-www-form-urlencoded"),
        "{request}"
    );
    assert!(request.contains("data=%5Bout%3Ajson%5D"), "{request}");
    assert!(request.contains("nwr(47."), "{request}");

    // naves.toml lists the extract, and the copy holds its data
    let listed = Project::load(dir.path()).unwrap();
    assert_eq!(listed.sources.osm, vec![PathBuf::from(OVERPASS_PBF)]);
    let (copy, manifest) = load_copy(dir.path()).unwrap().expect("the copy");
    assert_eq!(copy.nodes.len(), 4);
    assert!(copy.ways.contains_key(&2001));
    assert!(copy.relations.contains_key(&3001));
    assert_eq!(manifest.import.len(), 1);
    assert!(!manifest.import[0].refresh, "a project without a copy");
    let lines = lines.into_inner().unwrap();
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("wrote osm/overpass.osm.pbf")),
        "{lines:?}"
    );
}

#[test]
fn an_answer_without_elements_is_refused() {
    let (dir, project) = project_dir();
    let server = Server::serve(br#"{"version":0.6,"elements":[]}"#);
    let error = fetch_osm(dir.path(), &project, &server.endpoint(), &|_| {}).unwrap_err();
    let text = error.to_string();
    assert!(text.contains("no OpenStreetMap element"), "{text}");
    assert!(!dir.path().join(OVERPASS_PBF).exists(), "nothing written");
    assert!(
        Project::load(dir.path()).unwrap().sources.osm.is_empty(),
        "nothing listed"
    );
}

#[test]
fn a_setting_changed_during_the_download_is_kept() {
    let (dir, project) = project_dir();
    let server = Server::serve(&std::fs::read(seed("valid")).unwrap());
    // the editor saves at once, while the fetch still holds the project it was given
    fetch_osm(dir.path(), &project, &server.endpoint(), &|line| {
        if line.starts_with("wrote ") {
            let mut edited = Project::load(dir.path()).unwrap();
            edited.name = "Renamed".to_string();
            edited.save(dir.path()).unwrap();
        }
    })
    .unwrap();
    let saved = Project::load(dir.path()).unwrap();
    assert_eq!(saved.name, "Renamed");
    assert_eq!(saved.sources.osm, vec![PathBuf::from(OVERPASS_PBF)]);
}
