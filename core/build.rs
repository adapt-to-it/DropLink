//! Crea `src/build_version.rs` se manca (checkout pulito senza `scripts/version.sh`),
//! con lo stesso formato dello script: {n_commits}.{sha}. Se c'è, lo lascia allo script.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8(out.stdout).ok()?.trim().to_string())
}

fn main() {
    let path = std::path::Path::new("src/build_version.rs");
    println!("cargo:rerun-if-changed=src/build_version.rs");
    if path.exists() {
        return;
    }
    let sha = git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let branch = git(&["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let version = match git(&["rev-list", "--count", "HEAD"]) {
        Some(n) => format!("{n}.{sha}"),
        None => "0.0.0".into(),
    };
    let content = format!(
        "// AUTO-GENERATO da core/build.rs (manca scripts/version.sh) — NON modificare a mano.\n\
         // Versione del core calcolata da git al momento del build.\n\
         // Formato: {{n_commits}}.{{sha}}\n\n\
         pub const BUILD_VERSION: &str = \"{version}\";\n\
         pub const BUILD_BRANCH_NAME: &str = \"{branch}\";\n\
         pub const BUILD_COMMIT_SHA: &str = \"{sha}\";\n"
    );
    std::fs::write(path, content).expect("scrittura di src/build_version.rs");
}
