//! Translates the configuration of Frigate.
//!
//! Only what has a counterpart is taken over. The rest is said in words, so
//! that nobody relies on something that is gone. Messages never contain
//! addresses, because those contain passwords.

use std::collections::{BTreeMap, BTreeSet};

use config::{Object, Polygon};
use serde_json::{Map, Value, json};
use url::Url;

/// go2rtc inside Frigate.
const LOCAL: [&str; 4] = ["127.0.0.1", "localhost", "::1", "[::1]"];

/// One camera of the other recorder.
#[derive(Debug)]
pub struct Found {
    pub name: String,
    /// Settings as `config::Settings::change` takes them, with passwords.
    /// `None` if the camera cannot be recorded here.
    pub settings: Option<Map<String, Value>>,
    /// What is different from before.
    pub notes: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Import {
    pub cameras: Vec<Found>,
    /// For how long recordings stay on all cameras, as in `[storage]`.
    pub storage: Map<String, Value>,
    /// Names such as `FRIGATE_RTSP_PASSWORD` that stand for something unknown.
    pub missing: Vec<String>,
}

/// `variables` are what Frigate got from its environment.
pub fn frigate(text: &str, variables: &BTreeMap<String, String>) -> Result<Import, String> {
    let options =
        serde_saphyr::options! { duplicate_keys: serde_saphyr::DuplicateKeyPolicy::LastWins };
    // The error may quote the text, passwords included.
    let all: Value =
        serde_saphyr::from_str_with_options(text, options).map_err(|e| match e.location() {
            Some(l) => format!("line {} is not valid YAML", l.line()),
            None => "this is not valid YAML".into(),
        })?;
    let mut missing = BTreeSet::new();
    let all = fill(all, variables, &mut missing);
    let cameras = all
        .get("cameras")
        .and_then(Value::as_object)
        .filter(|c| !c.is_empty())
        .ok_or("there are no cameras in this file; it should be Frigate's config.yml")?;
    let mut found: Vec<_> = cameras
        .iter()
        .map(|(name, c)| (order(c), camera(&all, name, c)))
        .collect();
    // Stable, so without an order they stay as they are written.
    found.sort_by_key(|(order, _)| *order);
    Ok(Import {
        storage: days(&all, &Value::Null, true).into_iter().collect(),
        cameras: found.into_iter().map(|(_, c)| c).collect(),
        missing: missing.into_iter().collect(),
    })
}

/// Puts variables into every text. Frigate writes them as `{FRIGATE_NAME}`.
fn fill(value: Value, known: &BTreeMap<String, String>, missing: &mut BTreeSet<String>) -> Value {
    match value {
        Value::String(text) => {
            let mut result = String::new();
            let mut rest = text.as_str();
            while let Some((before, after)) = rest.split_once("{FRIGATE_") {
                let Some((name, after)) = after.split_once('}') else {
                    break;
                };
                let name = format!("FRIGATE_{name}");
                result += before;
                match known.get(&name) {
                    // They stand inside addresses.
                    Some(v) => result.extend(
                        url::form_urlencoded::byte_serialize(v.as_bytes())
                            .map(|p| p.replace('+', "%20")),
                    ),
                    None => {
                        result += &format!("{{{name}}}");
                        missing.insert(name);
                    }
                }
                rest = after;
            }
            Value::String(result + rest)
        }
        Value::Array(list) => list.into_iter().map(|v| fill(v, known, missing)).collect(),
        Value::Object(map) => {
            let filled = map.into_iter().map(|(k, v)| (k, fill(v, known, missing)));
            Value::Object(filled.collect())
        }
        other => other,
    }
}

/// Follows keys such as `["ui", "order"]`.
fn at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let found = path.iter().try_fold(value, |v, key| v.get(key))?;
    (!found.is_null()).then_some(found)
}

/// A setting of the camera, or else the one for all of them.
fn either<'a>(all: &'a Value, camera: &'a Value, path: &[&str]) -> Option<&'a Value> {
    at(camera, path).or_else(|| at(all, path))
}

fn order(camera: &Value) -> i64 {
    at(camera, &["ui", "order"])
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

/// One text or a list of them.
fn texts(value: Option<&Value>) -> Vec<&str> {
    match value {
        Some(Value::String(one)) => vec![one],
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

const ODD: &str = "it is received in a way that is not supported here";

/// The address of the camera itself, also if Frigate goes through its go2rtc.
fn direct(all: &Value, path: &str, depth: u32) -> Result<String, &'static str> {
    // What follows is meant for go2rtc.
    let path = path.trim().split('#').next().unwrap_or_default();
    let bare = path.strip_prefix("ffmpeg:").unwrap_or(path);
    let streams = at(all, &["go2rtc", "streams"]);
    let through = |name: &str| -> Result<String, &'static str> {
        let sources = texts(streams.and_then(|s| s.get(name)));
        if depth > 3 || sources.is_empty() {
            return Err("its stream is not among the streams of go2rtc in this file");
        }
        let mut why = "";
        for source in sources {
            match direct(all, source, depth + 1) {
                Ok(address) => return Ok(address),
                Err(e) => why = e,
            }
        }
        Err(why)
    };
    if !bare.contains("://") {
        return if streams.and_then(|s| s.get(bare)).is_some() {
            through(bare)
        } else {
            Err(ODD)
        };
    }
    // A variable whose value is not known would make the address invalid.
    let url = Url::parse(&bare.replace(['{', '}'], "")).map_err(|_| "its address is not valid")?;
    let local = url.host_str().is_some_and(|h| LOCAL.contains(&h));
    if local && matches!(url.port(), Some(8554) | None) {
        return through(url.path().trim_matches('/'));
    }
    match url.scheme() {
        scheme if config::receives(scheme) => Ok(bare.to_owned()),
        _ => Err(ODD),
    }
}

/// Points as Frigate writes them: `x,y,x,y`, as shares or in pixels.
fn polygon(text: &str, size: Option<(f64, f64)>) -> Option<Vec<[f64; 2]>> {
    let numbers: Option<Vec<f64>> = text.split(',').map(|n| n.trim().parse().ok()).collect();
    let numbers = numbers?;
    if numbers.len() < 6 || numbers.len() % 2 != 0 {
        return None;
    }
    let (width, height) = if numbers.iter().all(|n| *n <= 1.0) {
        (1.0, 1.0)
    } else {
        size?
    };
    let place = |n: f64, of: f64| ((n / of).clamp(0.0, 1.0) * 1000.0).round() / 1000.0;
    let points = numbers
        .chunks(2)
        .map(|p| [place(p[0], width), place(p[1], height)]);
    Some(points.collect())
}

/// Older versions allow one polygon as a list of its points.
fn polygons(value: Option<&Value>, size: Option<(f64, f64)>) -> (Vec<Vec<[f64; 2]>>, bool) {
    let texts = texts(value);
    let joined = texts.join(",");
    let one = texts.len() > 1 && texts.iter().all(|t| t.split(',').count() == 2);
    let parts = if one { vec![joined.as_str()] } else { texts };
    let parts: Vec<_> = parts.into_iter().filter(|t| !t.trim().is_empty()).collect();
    let read: Vec<_> = parts.iter().filter_map(|t| polygon(t, size)).collect();
    let whole = read.len() == parts.len();
    (read, whole)
}

fn list(names: &[&str]) -> String {
    names.join(", ")
}

/// "Front door" for `front_door` and for `frontDoor`.
fn readable(name: &str) -> String {
    let mut result = String::new();
    let mut before = ' ';
    for c in name.chars() {
        let word = c.is_uppercase() && before.is_lowercase();
        if (word || c == '_' || c == '-') && !result.is_empty() {
            result.push(' ');
        }
        if result.is_empty() {
            result.extend(c.to_uppercase());
        } else if word {
            result.extend(c.to_lowercase());
        } else if c != '_' && c != '-' {
            result.push(c);
        }
        before = c;
    }
    result
}

fn camera(all: &Value, name: &str, c: &Value) -> Found {
    let mut notes = Vec::new();
    let (main, sub, udp) = match streams(all, c) {
        Ok(found) => found,
        Err(why) => {
            return Found {
                name: name.to_owned(),
                settings: None,
                notes: vec![format!("Cannot be taken over: {why}.")],
            };
        }
    };
    let mut result = Map::new();
    let mut set = |key: &str, value: Value| result.insert(key.to_owned(), value);
    set("name", name.into());
    set("main", main.into());
    let title = at(c, &["friendly_name"]).and_then(Value::as_str);
    let title = title.map_or_else(|| readable(name), str::to_owned);
    set("title", title.into());
    let has_sub = sub.is_some();
    match sub {
        Some(sub) => set("sub", sub.into()),
        None => {
            notes.push("It has no second, smaller stream, so nothing is detected on it.".into());
            None
        }
    };
    if udp {
        set("transport", "udp".into());
    }
    if at(c, &["enabled"]) == Some(&Value::Bool(false)) {
        set("enabled", false.into());
    }
    let groups = groups(all, name);
    if !groups.is_empty() {
        set("group", groups.into());
    }
    let looks = detect(all, c, has_sub, &mut notes);
    let watched = looks.get("enabled") != Some(&Value::Bool(false));
    if either(all, c, &["record", "enabled"]) != Some(&Value::Bool(true)) {
        notes.push("Frigate did not record it, Ninelives records every camera.".into());
    } else {
        let days = |c| days(all, c, watched);
        if watched && !days(c).iter().any(|(k, _)| k == "keep_days") {
            notes.push("Frigate deleted its recordings without motion or events. Here they stay as long as is set for all cameras.".into());
        }
        // The same as on all cameras is not a setting of this one.
        let usual = days(&Value::Null);
        for (key, days) in days(c).into_iter().filter(|d| !usual.contains(d)) {
            set(&key, days);
        }
    }
    set("detect", looks);
    Found {
        name: name.to_owned(),
        settings: Some(result),
        notes,
    }
}

/// For how long recordings stay. All versions of Frigate since 0.13 are understood.
/// `watched` means that events are looked for, so it is known what has any.
fn days(all: &Value, c: &Value, watched: bool) -> Vec<(String, Value)> {
    let record = |path: &[&str]| either(all, c, &[&["record"], path].concat());
    if record(&["enabled"]) != Some(&Value::Bool(true)) {
        return Vec::new();
    }
    let number = |path: &[&str]| record(path).and_then(Value::as_f64).filter(|d| *d > 0.0);
    let mode = record(&["retain", "mode"]).and_then(Value::as_str);
    let motion_only = mode.is_some_and(|m| m != "all");
    let kept = number(&["retain", "days"]);
    let ordinary = number(&["continuous", "days"]).or(kept.filter(|_| !motion_only));
    let motion = number(&["motion", "days"]).or(kept.filter(|_| motion_only));
    let events = [
        &["alerts", "retain", "days"][..],
        &["detections", "retain", "days"],
        &["events", "retain", "default"],
    ];
    let events = events.into_iter().filter_map(number).reduce(f64::max);
    if !watched {
        let longest = [ordinary, motion].into_iter().flatten().reduce(f64::max);
        let longest = longest.map(|d| ("keep_days".to_owned(), json!(d)));
        return longest.into_iter().collect();
    }
    // What stays no longer than the rest needs no number of its own.
    let longer = |days: Option<f64>| days.filter(|d| ordinary.is_none_or(|o| *d > o));
    [
        ("keep_days", ordinary),
        ("keep_motion_days", longer(motion)),
        ("keep_events_days", longer(events)),
    ]
    .into_iter()
    .filter_map(|(key, days)| Some((key.to_owned(), json!(days?))))
    .collect()
}

type Streams = (String, Option<String>, bool);

/// The recorded stream, the one for detection and whether they come over UDP.
fn streams(all: &Value, c: &Value) -> Result<Streams, &'static str> {
    let inputs = at(c, &["ffmpeg", "inputs"]).and_then(Value::as_array);
    let inputs = inputs.ok_or("it has no input")?;
    let with = |role: &str| {
        inputs
            .iter()
            .find(|i| texts(i.get("roles")).contains(&role))
    };
    let (record, look) = (with("record"), with("detect"));
    let main = record
        .or(look)
        .or(inputs.first())
        .ok_or("it has no input")?;
    let address = |input: &Value| {
        let path = input.get("path").and_then(Value::as_str);
        direct(all, path.ok_or("an input has no address")?, 0)
    };
    let first = address(main)?;
    let second = look.and_then(|i| address(i).ok()).filter(|s| *s != first);
    let udp = either(all, c, &["ffmpeg", "input_args"]).or(main.get("input_args"));
    let udp = texts(udp)
        .iter()
        .any(|a| a.contains("rtsp-udp") || a.contains("rtsp_transport udp"));
    Ok((first, second, udp))
}

fn groups(all: &Value, name: &str) -> Vec<String> {
    let groups = at(all, &["camera_groups"]).and_then(Value::as_object);
    let mut groups: Vec<_> = groups.into_iter().flatten().collect();
    groups.sort_by_key(|(_, g)| at(g, &["order"]).and_then(Value::as_i64).unwrap_or(0));
    let has = |g: &Value| texts(g.get("cameras")).contains(&name);
    groups
        .into_iter()
        .filter(|(_, g)| has(g))
        .map(|(n, _)| n.clone())
        .collect()
}

fn detect(all: &Value, c: &Value, has_sub: bool, notes: &mut Vec<String>) -> Value {
    let mut result = Map::new();
    // The default changed with version 0.16, which writes its number down.
    let version = at(all, &["version"]).map(|v| v.to_string().trim_matches('"').to_owned());
    let new = version.is_some_and(|v| v.as_str() >= "0.16");
    let wanted = either(all, c, &["detect", "enabled"]).and_then(Value::as_bool);
    let wanted = wanted.unwrap_or(!new);
    if !wanted {
        result.insert("enabled".into(), false.into());
        if has_sub {
            notes.push("Detection is off, as in Frigate.".into());
        }
    }
    let tracked = texts(either(all, c, &["objects", "track"]));
    let tracked = if tracked.is_empty() {
        vec!["person"]
    } else {
        tracked
    };
    let (mut known, unknown): (Vec<_>, Vec<_>) = tracked
        .into_iter()
        .partition(|o| Object::from_name(o).is_some());
    // Frigate calls trucks cars.
    if known.contains(&"car") && !known.contains(&"truck") {
        known.push("truck");
    }
    if !unknown.is_empty() && wanted {
        notes.push(format!("Not looked for here: {}.", list(&unknown)));
    }
    if known.is_empty() {
        result.insert("enabled".into(), false.into());
    } else {
        result.insert("objects".into(), json!(known));
    }

    let number = |key| either(all, c, &["detect", key]).and_then(Value::as_f64);
    let size = number("width").zip(number("height"));
    let mut whole = true;
    let (masks, good) = polygons(at(c, &["objects", "mask"]), size);
    whole &= good;
    if !masks.is_empty() {
        result.insert("masks".into(), json!(masks));
    }
    let mut ignore = Vec::new();
    for object in &known {
        let (areas, good) = polygons(at(c, &["objects", "filters", *object, "mask"]), size);
        whole &= good;
        // It was drawn for what Frigate calls a car.
        let objects = if *object == "car" {
            vec!["car", "truck"]
        } else {
            vec![*object]
        };
        let new = areas.into_iter();
        ignore.extend(new.map(|area| json!({ "objects": objects, "area": area })));
    }
    if !ignore.is_empty() {
        result.insert("ignore".into(), ignore.into());
    }
    let mut zones = Vec::new();
    let units = at(all, &["ui", "unit_system"]).and_then(Value::as_str);
    let feet = units == Some("imperial");
    for (name, zone) in at(c, &["zones"])
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let (areas, good) = polygons(zone.get("coordinates"), size);
        whole &= good && !areas.is_empty();
        let title = zone
            .get("friendly_name")
            .and_then(Value::as_str)
            .unwrap_or(name);
        let stay = zone.get("loitering_time").and_then(Value::as_f64);
        let stay = stay.filter(|s| *s > 0.0 && *s <= 3600.0);
        let measured = numbers(zone.get("distances"));
        let sides = sides(&measured, feet).filter(|_| areas.first().is_some_and(|a| is_road(a)));
        if !measured.is_empty() && sides.is_none() {
            notes.push(format!(
                "Zone {title}: its distances are left out. To measure speed here, it has to be a rectangle on the ground."
            ));
        }
        zones.extend(areas.into_iter().take(1).map(|area| {
            let mut zone = json!({ "name": title, "area": area });
            if let Some(stay) = stay {
                zone["stay_s"] = stay.into();
            }
            if let Some(sides) = sides {
                zone["size_m"] = json!(sides);
            }
            zone
        }));
    }
    if !zones.is_empty() {
        result.insert("zones".into(), zones.into());
    }
    if !whole {
        notes.push("Some areas could not be read. Draw them again.".into());
    }
    if at(c, &["motion", "mask"])
        .is_some_and(|m| !texts(Some(m)).iter().all(|t| t.trim().is_empty()))
    {
        notes.push("The motion mask is left out, because here it would hide people, too.".into());
    }
    let filters = either(all, c, &["objects", "filters"]);
    if filters.is_some() && wanted {
        notes.push(
            "Limits for scores and sizes are left out, because the model is another one.".into(),
        );
    }
    Value::Object(result)
}

/// A list, or a text with commas.
fn numbers(value: Option<&Value>) -> Vec<f64> {
    let number = |v: &Value| match v {
        Value::String(text) => text.trim().parse().ok(),
        v => v.as_f64(),
    };
    match value {
        Some(Value::String(text)) => text
            .split(',')
            .filter_map(|t| t.trim().parse().ok())
            .collect(),
        Some(Value::Array(list)) => list.iter().filter_map(number).collect(),
        _ => Vec::new(),
    }
}

/// Otherwise the settings with it would be refused, and with them all cameras.
#[allow(clippy::cast_possible_truncation, reason = "from 0 to 1")]
fn is_road(area: &[[f64; 2]]) -> bool {
    let points = area.iter().map(|p| p.map(|v| v as f32));
    Polygon(points.collect()).is_road()
}

/// Frigate knows all four sides of a zone, and here it is a rectangle. If those that face each
/// other are about the same, it is one, measured with little care.
fn sides(measured: &[f64], feet: bool) -> Option<[f64; 2]> {
    let [a, b, c, d] = *measured else { return None };
    let metres = if feet { 0.3048 } else { 1.0 };
    let side = |x: f64, y: f64| {
        let mean = (x + y) / 2.0 * metres;
        let same = (x - y).abs() <= 0.2 * x.max(y);
        (same && (1.0..=1000.0).contains(&mean)).then(|| (mean * 10.0).round() / 10.0)
    };
    Some([side(a, c)?, side(b, d)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "
version: 0.15-1
mqtt: { enabled: false }
detect: { width: 640, height: 480 }
record: { enabled: true, retain: { days: 7, mode: all } }
objects: { track: [person, cat, elephant] }
go2rtc:
  streams:
    gate:
      - rtsp://me:p%23w@10.0.0.1:554/main#backchannel=0
      - ffmpeg:gate#audio=aac
    gate_sub: rtsp://me:p%23w@10.0.0.1:554/sub
    door: ffmpeg:device?video=0
x: &inputs
  input_args: preset-rtsp-udp
camera_groups:
  Street: { cameras: [yard], order: 2 }
  Outside: { cameras: [gate, yard], order: 1 }
cameras:
  yard:
    ui: { order: 2 }
    enabled: false
    ffmpeg:
      <<: *inputs
      inputs:
        - path: rtsp://viewer:{FRIGATE_RTSP_PASSWORD}@10.0.0.2/cam?channel=1&subtype=0
          roles: [record, detect]
    record: { retain: { days: 3, mode: motion } }
    objects: { track: [elephant] }
  gate:
    friendly_name: Front gate
    ui: { order: 1 }
    ffmpeg:
      inputs:
        - { path: 'rtsp://127.0.0.1:8554/gate', input_args: preset-rtsp-restream, roles: [record] }
        - { path: 'rtsp://127.0.0.1:8554/gate_sub', roles: [detect, audio] }
    objects:
      mask: 0,0,640,0,640,48
      filters: { person: { threshold: 0.8 }, cat: { mask: '0.5,0.5,1,0.5,1,1' } }
    motion: { mask: ['0.1,0.1,0.2,0.1,0.2,0.2'] }
    zones:
      drive: { coordinates: '0.2,0.5,0.8,0.5,1,1,0,1' }
      old: { coordinates: ['0,0', '320,0', '320,240'], friendly_name: Old one, loitering_time: 4 }
  door:
    ffmpeg: { inputs: [{ path: 'rtsp://127.0.0.1:8554/door', roles: [detect] }] }
";

    fn read(text: &str) -> Import {
        frigate(text, &BTreeMap::new()).unwrap()
    }

    #[test]
    fn cameras_keep_their_order_and_get_readable_names() {
        let camera = "{ ffmpeg: { inputs: [{ path: 'rtsp://h/', roles: [record] }] } }";
        let import = read(&format!(
            "cameras: {{ yardByKitchen: {camera}, front_door: {camera}, cam2: {camera}, TV: {camera} }}"
        ));
        let titles: Vec<_> = import
            .cameras
            .iter()
            .map(|c| c.settings.as_ref().unwrap()["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, ["Yard by kitchen", "Front door", "Cam2", "TV"]);
    }

    #[test]
    fn cameras_without_rtsp_are_taken_over_as_well() {
        for address in [
            "https://10.0.0.7/flv",
            "rtsps://10.0.0.7:7441/a",
            "rtmp://10.0.0.7/b",
        ] {
            let import = read(&format!(
                "go2rtc: {{ streams: {{ door: 'ffmpeg:{address}#video=copy' }} }}\n\
                 cameras: {{ door: {{ ffmpeg: {{ inputs: [\
                 {{ path: 'rtsp://127.0.0.1:8554/door', roles: [record] }}] }} }} }}"
            ));
            let settings = import.cameras[0].settings.as_ref().unwrap();
            assert_eq!(settings["main"], address);
        }
    }

    #[test]
    fn trucks_are_cars_in_frigate() {
        let tracked = |list: &str| {
            let config = format!(
                "cameras: {{ a: {{ ffmpeg: {{ inputs: [{{ path: rtsp://10.0.0.1/a, roles: [record, detect] }}] }}, \
                 objects: {{ track: [{list}] }} }} }}"
            );
            read(&config).cameras[0].settings.as_ref().unwrap()["detect"]["objects"].clone()
        };
        assert_eq!(
            tracked("person, car, bird"),
            json!(["person", "car", "bird", "truck"])
        );
        assert_eq!(tracked("person"), json!(["person"]));
    }

    #[test]
    fn measured_zones_measure_here_as_well() {
        const ROAD: &str = "0.4,0.3,0.6,0.3,0.9,0.9,0.1,0.9";
        let drawn = |corners: &str, distances: &str, units: &str| {
            let import = read(&format!(
                "ui: {{ unit_system: {units} }}\n\
                 cameras: {{ a: {{ ffmpeg: {{ inputs: [{{ path: rtsp://10.0.0.1/a, roles: [record, detect] }}] }}, \
                 zones: {{ road: {{ coordinates: '{corners}', distances: {distances} }} }} }} }}"
            ));
            let camera = &import.cameras[0];
            let zone = camera.settings.as_ref().unwrap()["detect"]["zones"][0].clone();
            (
                zone["size_m"].clone(),
                camera.notes.join(" ").contains("distances"),
            )
        };
        let zone = |distances: &str, units: &str| drawn(ROAD, distances, units);
        assert_eq!(
            zone("'10,12,11,13'", "metric"),
            (json!([10.5, 12.5]), false)
        );
        assert_eq!(
            zone("[10, 100, 10, 100]", "imperial"),
            (json!([3.0, 30.5]), false)
        );
        assert_eq!(zone("'10,12,20,13'", "metric"), (json!(null), true));
        assert_eq!(zone("'10,12'", "metric"), (json!(null), true));
        // One corner goes inwards. Settings with that are refused, and no camera would be added.
        let bent = "0.4,0.3,0.6,0.3,0.5,0.4,0.1,0.9";
        assert_eq!(drawn(bent, "'10,12,11,13'", "metric"), (json!(null), true));
    }

    #[test]
    fn cameras_are_translated() {
        let import = read(CONFIG);
        assert_eq!(import.missing, ["FRIGATE_RTSP_PASSWORD"]);
        let names: Vec<_> = import.cameras.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["door", "gate", "yard"]);

        assert!(import.cameras[0].settings.is_none());
        assert!(import.cameras[0].notes[0].contains("not supported"));

        let expected = json!({
            "name": "gate",
            "title": "Front gate",
            "main": "rtsp://me:p%23w@10.0.0.1:554/main",
            "sub": "rtsp://me:p%23w@10.0.0.1:554/sub",
            "group": ["Outside"],
            "detect": {
                "objects": ["person", "cat"],
                "masks": [[[0.0, 0.0], [1.0, 0.0], [1.0, 0.1]]],
                "ignore": [{ "objects": ["cat"], "area": [[0.5, 0.5], [1.0, 0.5], [1.0, 1.0]] }],
                "zones": [
                    { "name": "drive", "area": [[0.2, 0.5], [0.8, 0.5], [1.0, 1.0], [0.0, 1.0]] },
                    { "name": "Old one", "area": [[0.0, 0.0], [0.5, 0.0], [0.5, 0.5]], "stay_s": 4.0 },
                ],
            },
        });
        assert_eq!(
            Value::Object(import.cameras[1].settings.clone().unwrap()),
            expected
        );
        let notes = import.cameras[1].notes.join(" ");
        for part in ["elephant", "motion mask", "scores"] {
            assert!(notes.contains(part), "{part} missing in {notes}");
        }

        let yard = import.cameras[2].settings.as_ref().unwrap();
        assert_eq!(yard["transport"], "udp");
        assert_eq!(yard["enabled"], false);
        assert_eq!(yard["keep_days"], 3.0);
        assert_eq!(yard["group"], json!(["Outside", "Street"]));
        assert_eq!(yard["detect"], json!({ "enabled": false }));
        assert!(!yard.contains_key("sub"));
        assert!(import.cameras[2].notes.join(" ").contains("no second"));
    }

    #[test]
    fn days_are_understood_in_every_version() {
        let kept = |record: &str| {
            let text = format!(
                "record: {{ enabled: true, {record} }}\ncameras:\n  gate:\n    detect: {{ enabled: true }}\n    ffmpeg:\n      inputs:\n        - {{ path: 'rtsp://10.0.0.1/main', roles: [record] }}\n        - {{ path: 'rtsp://10.0.0.1/sub', roles: [detect] }}\n"
            );
            let import = frigate(&text, &BTreeMap::new()).unwrap();
            // All of it is the same for every camera, so it belongs to none.
            let camera = import.cameras[0].settings.as_ref().unwrap();
            assert!(!camera.keys().any(|k| k.starts_with("keep")));
            let days = ["keep_days", "keep_motion_days", "keep_events_days"];
            (
                days.map(|k| import.storage.get(k).and_then(Value::as_f64)),
                import.cameras[0].notes.join(" "),
            )
        };
        // 0.14 to 0.16
        let (days, notes) = kept(
            "retain: { days: 7, mode: all }, alerts: { retain: { days: 30 } }, detections: { retain: { days: 14 } }",
        );
        assert_eq!(days, [Some(7.0), None, Some(30.0)]);
        assert!(!notes.contains("deleted"), "{notes}");
        let (days, notes) =
            kept("retain: { days: 3, mode: motion }, alerts: { retain: { days: 30 } }");
        assert_eq!(days, [None, Some(3.0), Some(30.0)]);
        assert!(notes.contains("deleted its recordings without"), "{notes}");
        // 0.17
        let (days, _) = kept("continuous: { days: 2 }, motion: { days: 5 }");
        assert_eq!(days, [Some(2.0), Some(5.0), None]);
        // 0.13
        assert_eq!(
            kept("retain: { days: 7 }, events: { retain: { default: 10 } }").0,
            [Some(7.0), None, Some(10.0)]
        );
        // Fewer days than for everything mean nothing.
        assert_eq!(
            kept("retain: { days: 20 }, alerts: { retain: { days: 10 } }").0,
            [Some(20.0), None, None]
        );
    }

    #[test]
    fn variables_are_put_in() {
        let known = [("FRIGATE_RTSP_PASSWORD".to_owned(), "a b#1".to_owned())].into();
        let import = frigate(CONFIG, &known).unwrap();
        assert!(import.missing.is_empty());
        let main = &import.cameras[2].settings.as_ref().unwrap()["main"];
        assert_eq!(
            main,
            "rtsp://viewer:a%20b%231@10.0.0.2/cam?channel=1&subtype=0"
        );
    }

    #[test]
    fn detection_follows_the_version() {
        let with = |head: &str| {
            let text = format!(
                "{head}\ncameras: {{ a: {{ ffmpeg: {{ inputs: [{{ path: 'rtsp://h/', roles: [detect] }}] }} }} }}"
            );
            let import = read(&text);
            import.cameras[0].settings.as_ref().unwrap()["detect"]["enabled"].clone()
        };
        assert_eq!(with(""), Value::Null);
        assert_eq!(with("version: 0.15-1"), Value::Null);
        assert_eq!(with("version: 0.16-0"), false);
        assert_eq!(
            with("version: 0.16-0\ndetect: { enabled: true }"),
            Value::Null
        );
    }

    #[test]
    fn errors_do_not_quote_the_file() {
        for text in [
            "cameras:\n  a: rtsp://u:hunter2@h: [",
            "cameras: {}",
            "- hunter2",
            "hunter2",
            "a: *hunter2",
            "",
        ] {
            let error = frigate(text, &BTreeMap::new()).unwrap_err();
            assert!(!error.contains("hunter2"), "{error}");
        }
        let import = read(
            "cameras: { a: { ffmpeg: { inputs: [{ path: 'ftp://u:hunter2@h/', roles: [record] }] } }, b: 5 }",
        );
        assert!(import.cameras.iter().all(|c| c.settings.is_none()));
        assert!(!format!("{import:?}").contains("hunter2"));
    }
}
