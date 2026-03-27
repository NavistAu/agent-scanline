use std::fs;
use std::io::Write;
use std::path::Path;

pub fn write_bridge(session_id: &str, remaining_pct: f64, used_pct: f64) {
    let tmpdir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string());
    let path = Path::new(&tmpdir).join(format!("claude-ctx-{session_id}.json"));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let json = format!(
        r#"{{"session_id":"{}","remaining_percentage":{},"used_pct":{},"timestamp":{}}}"#,
        session_id, remaining_pct, used_pct as u32, now
    );
    let tmp_path = path.with_extension("json.tmp");
    if let Ok(mut f) = fs::File::create(&tmp_path) {
        let _ = f.write_all(json.as_bytes());
        let _ = fs::rename(&tmp_path, &path);
    }
}
