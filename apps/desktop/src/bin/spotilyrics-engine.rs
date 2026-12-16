//! Read one lyrics query from stdin and write the response as JSON.
use spotilyrics_lyrics::online::{Library, Mode, Query, Source};
use std::io::{self, Read, Write};
fn run() -> Result<String, String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.iter().any(|s| s == "--mesh") {
        return serde_json::to_string(&spotilyrics_render::mesh::create(false, 1, None, 1))
            .map_err(|e| e.to_string());
    }
    let input = io::stdin().take(16 * 1024 * 1024);
    let req: serde_json::Value = serde_json::from_reader(input).map_err(|_| "format")?;
    let sheet = if let Some(raw) = req["raw"].as_str() {
        spotilyrics_lyrics::parse(raw, req["translation"].as_str()).map_err(|_| "format")?
    } else {
        let mode = if req["offline"] == true || args.iter().any(|s| s == "--offline") {
            Mode::Offline
        } else if req["refresh"] == true {
            Mode::Refresh
        } else {
            Mode::Normal
        };
        let lib = Library::new(
            std::env::var_os("SPOTILYRICS_LYRICS_CACHE").map(Into::into),
            mode,
        );
        let only = req["only"]
            .as_str()
            .map(|s| Source::parse(s).ok_or("unknown provider"))
            .transpose()?;
        let query: Query = serde_json::from_value(req.clone()).map_err(|_| "format")?;
        if req["search"] == true {
            return serde_json::to_string(&lib.candidates(&query, only)?)
                .map_err(|e| e.to_string());
        }
        lib.lookup(&query, only)?.sheet
    };
    serde_json::to_string(&sheet).map_err(|e| e.to_string())
}
fn main() -> io::Result<std::process::ExitCode> {
    use std::process::ExitCode;
    let (reply, status) = match run() {
        Ok(reply) => (reply, ExitCode::SUCCESS),
        Err(error) => (
            serde_json::json!({"error": error}).to_string(),
            ExitCode::FAILURE,
        ),
    };
    if let Err(err) = writeln!(io::stdout().lock(), "{reply}")
        && err.kind() != io::ErrorKind::BrokenPipe
    {
        return Err(err);
    }
    Ok(status)
}
