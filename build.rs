//! Embed the short git commit in `--version`, or "unknown" outside a checkout.

use std::path::Path;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (out.status.success() && !s.is_empty()).then_some(s)
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Ignore any enclosing repository when building a packaged crate.
    let dot_git = std::env::var_os("CARGO_MANIFEST_DIR").map(|d| Path::new(&d).join(".git"));
    let in_checkout = dot_git.as_ref().is_some_and(|p| p.exists());
    if !in_checkout && let Some(p) = &dot_git {
        // Cargo may share build-script results with package verification.
        // Watching the missing .git prevents reusing "unknown" in the checkout.
        println!("cargo:rerun-if-changed={}", p.display());
    }
    let sha = in_checkout
        .then(|| git(&["rev-parse", "--short", "HEAD"]))
        .flatten();
    if sha.is_some() {
        // Watch only existing paths to avoid rebuilding on every invocation.
        // logs/HEAD catches commits that recreate a loose ref after git gc.
        let head_ref = git(&["symbolic-ref", "-q", "HEAD"]);
        let watched = ["HEAD", "packed-refs", "logs/HEAD"]
            .into_iter()
            .chain(head_ref.as_deref());
        for path in watched {
            if let Some(p) = git(&["rev-parse", "--git-path", path])
                && Path::new(&p).exists()
            {
                println!("cargo:rerun-if-changed={p}");
            }
        }
    }
    println!(
        "cargo:rustc-env=CASTERM_GIT_SHA={}",
        sha.as_deref().unwrap_or("unknown")
    );
}
