use std::io::Read;
use claude_statusline::stdin;

fn main() {
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return;
    }
    let data: stdin::StdinData = match serde_json::from_str(&input) {
        Ok(d) => d,
        Err(_) => return,
    };
    let model = &data.model.display_name;
    print!("{model}");
}
