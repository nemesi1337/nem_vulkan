//! Generate a [Vulkan implicit-layer manifest] JSON for a `nem_vulkan`-based
//! layer.
//!
//! Intended to be called from a consumer crate's `build.rs`, where it resolves
//! the built `.so`'s absolute path and writes the manifest next to it:
//!
//! ```no_run
//! // build.rs
//! nem_vulkan_manifest::Manifest::new("VK_LAYER_NEM_perf_overlay", "libperformance_overlay.so")
//!     .description("nem performance overlay")
//!     .api_version("1.3.280")
//!     .disable_env("DISABLE_NEM_OVERLAY")
//!     .enable_env("ENABLE_NEM_OVERLAY") // omit for an always-on layer
//!     .emit();
//! ```
//!
//! The crate has no dependencies, so it is cheap to list under
//! `[build-dependencies]`. It is also re-exported as `nem_vulkan::manifest`.
//!
//! [Vulkan implicit-layer manifest]:
//! https://github.com/KhronosGroup/Vulkan-Loader/blob/main/docs/LoaderLayerInterface.md

use std::path::{Path, PathBuf};

/// The standard entry symbol emitted by `nem_vulkan::export_layer!`.
const NEGOTIATE_FN: &str = "vkNegotiateLoaderLayerInterfaceVersion";

/// Builder for a Vulkan implicit-layer manifest.
///
/// Activation is configurable: set [`enable_env`](Manifest::enable_env) to make
/// the layer opt-in (active only when that variable is set), or omit it for an
/// always-on layer gated solely by [`disable_env`](Manifest::disable_env).
#[derive(Clone, Debug)]
pub struct Manifest {
    name: String,
    library_file: String,
    layer_type: String,
    api_version: String,
    implementation_version: u32,
    description: Option<String>,
    disable_env: Option<String>,
    enable_env: Option<String>,
}

impl Manifest {
    /// Start a manifest for a layer named `name` (conventionally
    /// `VK_LAYER_<VENDOR>_<purpose>`), produced by the shared library file
    /// `library_file` (e.g. `libperformance_overlay.so`).
    pub fn new(name: impl Into<String>, library_file: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            library_file: library_file.into(),
            layer_type: "GLOBAL".to_string(),
            api_version: "1.3.280".to_string(),
            implementation_version: 1,
            description: None,
            disable_env: None,
            enable_env: None,
        }
    }

    /// Human-readable description shown by loader tools.
    pub fn description(mut self, d: impl Into<String>) -> Self {
        self.description = Some(d.into());
        self
    }

    /// Vulkan API version the layer targets (e.g. `"1.3.280"`).
    pub fn api_version(mut self, v: impl Into<String>) -> Self {
        self.api_version = v.into();
        self
    }

    /// Layer implementation version (bump on releases).
    pub fn implementation_version(mut self, v: u32) -> Self {
        self.implementation_version = v;
        self
    }

    /// Manifest `type` field. Defaults to `"GLOBAL"` (the value implicit layers
    /// use); rarely needs changing.
    pub fn layer_type(mut self, t: impl Into<String>) -> Self {
        self.layer_type = t.into();
        self
    }

    /// Environment variable that *disables* the layer when set (e.g.
    /// `"DISABLE_NEM_OVERLAY"`). Required by the loader for implicit layers; if
    /// unset here a sensible default is derived from the layer name.
    pub fn disable_env(mut self, var: impl Into<String>) -> Self {
        self.disable_env = Some(var.into());
        self
    }

    /// Environment variable that must be set for the layer to *activate* (e.g.
    /// `"ENABLE_NEM_OVERLAY"`). Present ⇒ the layer is opt-in; omit ⇒ the layer
    /// is always-on (gated only by [`disable_env`](Manifest::disable_env)).
    pub fn enable_env(mut self, var: impl Into<String>) -> Self {
        self.enable_env = Some(var.into());
        self
    }

    /// Render the manifest JSON for a given absolute `library_path`. Pure and
    /// deterministic — used by [`emit`](Manifest::emit) and by tests.
    pub fn to_json(&self, library_path: &str) -> String {
        let disable = self
            .disable_env
            .clone()
            .unwrap_or_else(|| default_disable_env(&self.name));

        let mut s = String::new();
        s.push_str("{\n");
        s.push_str("  \"file_format_version\": \"1.2.0\",\n");
        s.push_str("  \"layer\": {\n");
        push_field(&mut s, "name", &self.name, true);
        push_field(&mut s, "type", &self.layer_type, true);
        push_field(&mut s, "library_path", library_path, true);
        push_field(&mut s, "api_version", &self.api_version, true);
        push_field(
            &mut s,
            "implementation_version",
            &self.implementation_version.to_string(),
            true,
        );
        push_field(
            &mut s,
            "description",
            self.description.as_deref().unwrap_or(&self.name),
            true,
        );
        // functions: point the loader at our exported negotiate symbol.
        s.push_str(&format!(
            "    \"functions\": {{ \"{NEGOTIATE_FN}\": \"{NEGOTIATE_FN}\" }},\n"
        ));
        // disable_environment is required for implicit layers.
        s.push_str(&format!(
            "    \"disable_environment\": {{ \"{}\": \"1\" }}",
            json_escape(&disable)
        ));
        // enable_environment makes the layer opt-in; emit only if configured.
        if let Some(enable) = &self.enable_env {
            s.push_str(&format!(
                ",\n    \"enable_environment\": {{ \"{}\": \"1\" }}",
                json_escape(enable)
            ));
        }
        s.push('\n');
        s.push_str("  }\n");
        s.push_str("}\n");
        s
    }

    /// Resolve the built library's absolute path and write the manifest next to
    /// it (`<target>/<profile>/<name>.json`), returning the manifest path.
    ///
    /// Intended for `build.rs`; **panics** on I/O failure so the build fails
    /// loudly. Use [`try_emit`](Manifest::try_emit) for a non-panicking variant.
    pub fn emit(&self) -> PathBuf {
        self.try_emit()
            .unwrap_or_else(|e| panic!("nem_vulkan_manifest: failed to emit manifest: {e}"))
    }

    /// Like [`emit`](Manifest::emit) but returns an error instead of panicking.
    pub fn try_emit(&self) -> std::io::Result<PathBuf> {
        let artifact_dir = artifact_dir();
        let library_path = artifact_dir
            .as_ref()
            .map(|d| d.join(&self.library_file))
            .unwrap_or_else(|| PathBuf::from(format!("./{}", self.library_file)));
        let json = self.to_json(&library_path.to_string_lossy());

        let out_dir = artifact_dir.unwrap_or_else(|| PathBuf::from("."));
        let manifest_path = out_dir.join(format!("{}.json", self.name));
        std::fs::write(&manifest_path, json)?;
        Ok(manifest_path)
    }

    /// Also copy the emitted manifest into the user's implicit-layer directory
    /// (`$XDG_DATA_HOME/vulkan/implicit_layer.d/`, defaulting to
    /// `~/.local/share/...`) so the loader discovers it without extra env vars.
    /// Returns the installed path. Panics on failure (build-script convenience).
    pub fn install(&self) -> PathBuf {
        let emitted = self.emit();
        let dir = implicit_layer_dir()
            .expect("nem_vulkan_manifest: cannot resolve implicit_layer.d (set HOME or XDG_DATA_HOME)");
        std::fs::create_dir_all(&dir)
            .unwrap_or_else(|e| panic!("nem_vulkan_manifest: create {dir:?}: {e}"));
        let dest = dir.join(format!("{}.json", self.name));
        std::fs::copy(&emitted, &dest)
            .unwrap_or_else(|e| panic!("nem_vulkan_manifest: install to {dest:?}: {e}"));
        dest
    }
}

/// `<target>/<profile>` — where cargo places the final cdylib — derived from
/// `OUT_DIR` (`<target>/<profile>/build/<pkg>-<hash>/out`, so 3 levels up).
fn artifact_dir() -> Option<PathBuf> {
    let out_dir = std::env::var_os("OUT_DIR")?;
    Path::new(&out_dir).ancestors().nth(3).map(PathBuf::from)
}

fn implicit_layer_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return Some(Path::new(&xdg).join("vulkan/implicit_layer.d"));
    }
    let home = std::env::var_os("HOME")?;
    Some(Path::new(&home).join(".local/share/vulkan/implicit_layer.d"))
}

/// Default disable-env var derived from the layer name, e.g.
/// `VK_LAYER_NEM_perf_overlay` -> `DISABLE_NEM_PERF_OVERLAY`.
fn default_disable_env(name: &str) -> String {
    let core = name.strip_prefix("VK_LAYER_").unwrap_or(name);
    let mut s = String::from("DISABLE_");
    for ch in core.chars() {
        s.push(if ch.is_ascii_alphanumeric() {
            ch.to_ascii_uppercase()
        } else {
            '_'
        });
    }
    s
}

fn push_field(s: &mut String, key: &str, value: &str, trailing_comma: bool) {
    s.push_str(&format!("    \"{}\": \"{}\"", key, json_escape(value)));
    s.push_str(if trailing_comma { ",\n" } else { "\n" });
}

/// Escape a string for embedding in JSON (quotes, backslashes, control chars).
fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_in_manifest_has_both_env_blocks() {
        let json = Manifest::new("VK_LAYER_NEM_perf_overlay", "libperformance_overlay.so")
            .description("nem performance overlay")
            .api_version("1.3.280")
            .disable_env("DISABLE_NEM_OVERLAY")
            .enable_env("ENABLE_NEM_OVERLAY")
            .to_json("/abs/target/debug/libperformance_overlay.so");

        assert!(json.contains("\"name\": \"VK_LAYER_NEM_perf_overlay\""));
        assert!(json.contains("\"library_path\": \"/abs/target/debug/libperformance_overlay.so\""));
        assert!(json.contains("\"disable_environment\": { \"DISABLE_NEM_OVERLAY\": \"1\" }"));
        assert!(json.contains("\"enable_environment\": { \"ENABLE_NEM_OVERLAY\": \"1\" }"));
        assert!(json.contains(NEGOTIATE_FN));
    }

    #[test]
    fn always_on_manifest_omits_enable_env() {
        let json = Manifest::new("VK_LAYER_NEM_perf_overlay", "lib.so")
            .to_json("/abs/lib.so");
        assert!(json.contains("\"disable_environment\""));
        assert!(!json.contains("\"enable_environment\""));
        // Disable var defaulted from the layer name.
        assert!(json.contains("\"DISABLE_NEM_PERF_OVERLAY\": \"1\""));
    }

    #[test]
    fn escapes_special_characters() {
        let json = Manifest::new("L", "l.so")
            .description("has \"quotes\" and \\ slash")
            .to_json("/l.so");
        assert!(json.contains("has \\\"quotes\\\" and \\\\ slash"));
    }
}
