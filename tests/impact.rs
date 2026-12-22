use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

use zebot::api::{API_ROUTES, ApiErrorCode, BotStatusResponse, MAX_REQUEST_BODY_BYTES};
use zebot::comment_guard::scan_roots;
use zebot::discord::build_slash_commands;
use zebot::state::{BotStatus, DiscordConnectionState, PlaybackState, VoiceChannelKind};

const IMPACT_SNAPSHOT_REL_PATH: &str = "impact/surface.yaml";
const UPDATE_ENV_VAR: &str = "ZEBOT_UPDATE_IMPACT";

static TEMP_DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempImpactDir {
    path: PathBuf,
}

impl TempImpactDir {
    fn create(label: &str) -> io::Result<Self> {
        let id = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = manifest_root()
            .join("temp")
            .join(format!("zebot-impact-{label}-{}-{id}", process::id()));
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempImpactDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ImpactSnapshot {
    schema_version: u32,
    package: PackageSurface,
    http_api: HttpApiSurface,
    discord: DiscordSurface,
    state: StateSurface,
    guardrails: GuardrailsSurface,
    dependencies: DependenciesSurface,
    source_modules: Vec<String>,
    tests: TestsSurface,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PackageSurface {
    name: String,
    version: String,
    edition: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HttpApiSurface {
    auth: String,
    max_request_body_bytes: usize,
    routes: Vec<RouteSurface>,
    error_codes: Vec<ErrorCodeSurface>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct RouteSurface {
    method: String,
    path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ErrorCodeSurface {
    code: String,
    status: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DiscordSurface {
    slash_commands: Vec<SlashCommandSurface>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SlashCommandSurface {
    name: String,
    options: Vec<SlashOptionSurface>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SlashOptionSurface {
    name: String,
    kind: String,
    required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StateSurface {
    bot_status_fields: Vec<String>,
    discord_connection_states: Vec<String>,
    playback_states: Vec<String>,
    voice_channel_kinds: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GuardrailsSurface {
    build_script: String,
    unsafe_code: String,
    zero_rust_comments: bool,
    rust_lints: BTreeMap<String, String>,
    clippy_lints: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DependenciesSurface {
    direct: Vec<DependencySurface>,
    dev: Vec<DependencySurface>,
    build: Vec<DependencySurface>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DependencySurface {
    name: String,
    version: String,
    default_features: bool,
    features: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TestsSurface {
    total: usize,
    unit_total: usize,
    integration_total: usize,
    suites: Vec<TestSuiteSurface>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TestSuiteSurface {
    path: String,
    kind: &'static str,
    count: usize,
}

#[derive(Debug, Default)]
struct ParsedManifest {
    package_name: String,
    package_version: String,
    package_edition: String,
    package_build: String,
    dependencies: Vec<DependencySurface>,
    dev_dependencies: Vec<DependencySurface>,
    build_dependencies: Vec<DependencySurface>,
    rust_lints: BTreeMap<String, String>,
    clippy_lints: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnapshotSyncOutcome {
    Matched,
    Updated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SnapshotSyncError {
    Io(String),
    CrlfLineEndings(PathBuf),
    Mismatch { path: PathBuf, diff: String },
}

fn manifest_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn collect_live_snapshot(root: &Path) -> Result<ImpactSnapshot, String> {
    let cargo_toml_path = root.join("Cargo.toml");
    let cargo_toml_raw = fs::read_to_string(&cargo_toml_path)
        .map_err(|error| format!("failed to read {}: {error}", cargo_toml_path.display()))?;
    let manifest = parse_cargo_toml(&cargo_toml_raw)?;

    let mut routes: Vec<RouteSurface> = API_ROUTES
        .iter()
        .map(|route| RouteSurface {
            method: route.method.to_string(),
            path: route.path.to_string(),
        })
        .collect();
    routes.sort_by(|left, right| (&left.path, &left.method).cmp(&(&right.path, &right.method)));

    let mut error_codes: Vec<ErrorCodeSurface> = ApiErrorCode::ALL
        .iter()
        .map(|code| ErrorCodeSurface {
            code: code.as_str().to_string(),
            status: code.status_code(),
        })
        .collect();
    error_codes.sort_by(|left, right| left.code.cmp(&right.code));

    let slash_commands = collect_slash_commands()?;

    let status_value = serde_json::to_value(BotStatusResponse::from(BotStatus::default()))
        .map_err(|error| format!("failed to serialize BotStatusResponse: {error}"))?;
    let mut bot_status_fields: Vec<String> = status_value
        .as_object()
        .ok_or_else(|| "BotStatusResponse did not serialize to a JSON object".to_string())?
        .keys()
        .cloned()
        .collect();
    bot_status_fields.sort();

    let discord_connection_states = DiscordConnectionState::ALL
        .iter()
        .map(|state| state.as_str().to_string())
        .collect();
    let playback_states = PlaybackState::ALL
        .iter()
        .map(|state| state.as_str().to_string())
        .collect();
    let voice_channel_kinds = VoiceChannelKind::ALL
        .iter()
        .map(|kind| kind.as_str().to_string())
        .collect();

    let src_dir = root.join("src");
    let tests_dir = root.join("tests");
    let build_rs_path = root.join(&manifest.package_build);

    let comment_report = scan_roots(
        &[src_dir.as_path(), tests_dir.as_path()],
        &[build_rs_path.as_path()],
    )
    .map_err(|error| format!("failed to run comment guard scan: {error}"))?;
    let zero_rust_comments = build_rs_path.is_file() && comment_report.violations.is_empty();

    let unsafe_code = manifest
        .rust_lints
        .get("unsafe_code")
        .cloned()
        .unwrap_or_else(|| "allow".to_string());

    let src_files = collect_rust_files(root, &src_dir)?;
    let test_files = collect_rust_files(root, &tests_dir)?;

    let mut suites = Vec::new();
    let mut unit_total = 0;
    for rel_path in &src_files {
        let source = fs::read_to_string(root.join(rel_path))
            .map_err(|error| format!("failed to read {rel_path}: {error}"))?;
        let count = count_tests_in_source(&source);
        if count > 0 {
            unit_total += count;
            suites.push(TestSuiteSurface {
                path: rel_path.clone(),
                kind: "unit",
                count,
            });
        }
    }

    let mut integration_total = 0;
    for rel_path in &test_files {
        let source = fs::read_to_string(root.join(rel_path))
            .map_err(|error| format!("failed to read {rel_path}: {error}"))?;
        let count = count_tests_in_source(&source);
        if count > 0 {
            integration_total += count;
            suites.push(TestSuiteSurface {
                path: rel_path.clone(),
                kind: "integration",
                count,
            });
        }
    }
    suites.sort_by(|left, right| left.path.cmp(&right.path));

    Ok(ImpactSnapshot {
        schema_version: 1,
        package: PackageSurface {
            name: manifest.package_name,
            version: manifest.package_version,
            edition: manifest.package_edition,
        },
        http_api: HttpApiSurface {
            auth: "bearer".to_string(),
            max_request_body_bytes: MAX_REQUEST_BODY_BYTES,
            routes,
            error_codes,
        },
        discord: DiscordSurface { slash_commands },
        state: StateSurface {
            bot_status_fields,
            discord_connection_states,
            playback_states,
            voice_channel_kinds,
        },
        guardrails: GuardrailsSurface {
            build_script: manifest.package_build,
            unsafe_code,
            zero_rust_comments,
            rust_lints: manifest.rust_lints,
            clippy_lints: manifest.clippy_lints,
        },
        dependencies: DependenciesSurface {
            direct: manifest.dependencies,
            dev: manifest.dev_dependencies,
            build: manifest.build_dependencies,
        },
        source_modules: src_files,
        tests: TestsSurface {
            total: unit_total + integration_total,
            unit_total,
            integration_total,
            suites,
        },
    })
}

fn collect_slash_commands() -> Result<Vec<SlashCommandSurface>, String> {
    let serialized = serde_json::to_value(build_slash_commands())
        .map_err(|error| format!("failed to serialize Discord slash commands: {error}"))?;
    let commands_array = serialized
        .as_array()
        .ok_or_else(|| "build_slash_commands did not serialize to an array".to_string())?;

    let mut commands = Vec::with_capacity(commands_array.len());
    for entry in commands_array {
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "slash command missing string name".to_string())?
            .to_string();

        let mut options = Vec::new();
        if let Some(raw_options) = entry.get("options").and_then(Value::as_array) {
            for option in raw_options {
                let option_name = option
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("command '{name}' option missing name"))?
                    .to_string();
                let kind_code = option.get("type").and_then(Value::as_u64).ok_or_else(|| {
                    format!("command '{name}' option '{option_name}' missing type")
                })?;
                let required = option
                    .get("required")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                options.push(SlashOptionSurface {
                    name: option_name,
                    kind: discord_option_kind(kind_code),
                    required,
                });
            }
        }

        commands.push(SlashCommandSurface { name, options });
    }

    commands.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(commands)
}

fn discord_option_kind(type_code: u64) -> String {
    match type_code {
        1 => "sub_command".to_string(),
        2 => "sub_command_group".to_string(),
        3 => "string".to_string(),
        4 => "integer".to_string(),
        5 => "boolean".to_string(),
        6 => "user".to_string(),
        7 => "channel".to_string(),
        8 => "role".to_string(),
        9 => "mentionable".to_string(),
        10 => "number".to_string(),
        11 => "attachment".to_string(),
        other => format!("type_{other}"),
    }
}

fn collect_rust_files(root: &Path, dir: &Path) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    if !dir.is_dir() {
        return Ok(files);
    }
    collect_rust_files_recursive(root, dir, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_rust_files_recursive(
    root: &Path,
    dir: &Path,
    out: &mut Vec<String>,
) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|error| format!("failed to read directory {}: {error}", dir.display()))?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("failed to read entry in {}: {error}", dir.display()))?;
        paths.push(entry.path());
    }
    paths.sort();

    for path in paths {
        if path.is_dir() {
            collect_rust_files_recursive(root, &path, out)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            let relative = path
                .strip_prefix(root)
                .map_err(|error| format!("failed to strip prefix {}: {error}", path.display()))?;
            out.push(normalize_rel_path(relative));
        }
    }

    Ok(())
}

fn normalize_rel_path(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn parse_cargo_toml(content: &str) -> Result<ParsedManifest, String> {
    let mut manifest = ParsedManifest::default();
    let mut current_section = String::new();
    let mut direct_deps: BTreeMap<String, DependencySurface> = BTreeMap::new();
    let mut dev_deps: BTreeMap<String, DependencySurface> = BTreeMap::new();
    let mut build_deps: BTreeMap<String, DependencySurface> = BTreeMap::new();

    for (index, raw_line) in content.lines().enumerate() {
        let line_no = index + 1;
        let cleaned = strip_toml_comment(raw_line).trim();
        if cleaned.is_empty() {
            continue;
        }

        if cleaned.starts_with('[') && cleaned.ends_with(']') {
            current_section = cleaned[1..cleaned.len() - 1].trim().to_string();
            continue;
        }

        let Some((raw_key, raw_value)) = cleaned.split_once('=') else {
            return Err(format!(
                "Cargo.toml line {line_no}: expected key = value assignment"
            ));
        };
        let key = unquote_toml_key(raw_key.trim());
        let value = raw_value.trim();

        match current_section.as_str() {
            "package" => match key.as_str() {
                "name" => manifest.package_name = parse_toml_string(value, line_no)?,
                "version" => manifest.package_version = parse_toml_string(value, line_no)?,
                "edition" => manifest.package_edition = parse_toml_string(value, line_no)?,
                "build" => manifest.package_build = parse_toml_string(value, line_no)?,
                _ => {}
            },
            "dependencies" => {
                let dep = parse_dependency_entry(&key, value, line_no)?;
                direct_deps.insert(dep.name.clone(), dep);
            }
            "dev-dependencies" => {
                let dep = parse_dependency_entry(&key, value, line_no)?;
                dev_deps.insert(dep.name.clone(), dep);
            }
            "build-dependencies" => {
                let dep = parse_dependency_entry(&key, value, line_no)?;
                build_deps.insert(dep.name.clone(), dep);
            }
            "lints.rust" => {
                manifest
                    .rust_lints
                    .insert(key, parse_toml_lint_level(value, line_no)?);
            }
            "lints.clippy" => {
                manifest
                    .clippy_lints
                    .insert(key, parse_toml_lint_level(value, line_no)?);
            }
            section => {
                if let Some(dep_name) = section.strip_prefix("dependencies.") {
                    update_subtable_dependency(&mut direct_deps, dep_name, &key, value, line_no)?;
                } else if let Some(dep_name) = section.strip_prefix("dev-dependencies.") {
                    update_subtable_dependency(&mut dev_deps, dep_name, &key, value, line_no)?;
                } else if let Some(dep_name) = section.strip_prefix("build-dependencies.") {
                    update_subtable_dependency(&mut build_deps, dep_name, &key, value, line_no)?;
                }
            }
        }
    }

    manifest.dependencies = direct_deps.into_values().collect();
    manifest.dev_dependencies = dev_deps.into_values().collect();
    manifest.build_dependencies = build_deps.into_values().collect();
    Ok(manifest)
}

fn update_subtable_dependency(
    map: &mut BTreeMap<String, DependencySurface>,
    dep_name: &str,
    field: &str,
    value: &str,
    line_no: usize,
) -> Result<(), String> {
    let entry = map
        .entry(dep_name.to_string())
        .or_insert_with(|| DependencySurface {
            name: dep_name.to_string(),
            version: String::new(),
            default_features: true,
            features: Vec::new(),
        });

    match field {
        "version" => entry.version = parse_toml_string(value, line_no)?,
        "default-features" => entry.default_features = parse_toml_bool(value, line_no)?,
        "features" => {
            let mut features = parse_toml_string_array(value, line_no)?;
            features.sort();
            entry.features = features;
        }
        _ => {}
    }

    Ok(())
}

fn parse_dependency_entry(
    name: &str,
    value: &str,
    line_no: usize,
) -> Result<DependencySurface, String> {
    if value.starts_with('"') || value.starts_with('\'') {
        return Ok(DependencySurface {
            name: name.to_string(),
            version: parse_toml_string(value, line_no)?,
            default_features: true,
            features: Vec::new(),
        });
    }

    if value.starts_with('{') && value.ends_with('}') {
        let inner = &value[1..value.len() - 1];
        let mut version = String::new();
        let mut default_features = true;
        let mut features = Vec::new();

        for part in split_top_level(inner, ',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((raw_k, raw_v)) = trimmed.split_once('=') else {
                return Err(format!(
                    "Cargo.toml line {line_no}: invalid inline table entry '{trimmed}'"
                ));
            };
            let k = unquote_toml_key(raw_k.trim());
            let v = raw_v.trim();
            match k.as_str() {
                "version" => version = parse_toml_string(v, line_no)?,
                "default-features" => default_features = parse_toml_bool(v, line_no)?,
                "features" => {
                    features = parse_toml_string_array(v, line_no)?;
                    features.sort();
                }
                _ => {}
            }
        }

        return Ok(DependencySurface {
            name: name.to_string(),
            version,
            default_features,
            features,
        });
    }

    Err(format!(
        "Cargo.toml line {line_no}: unsupported dependency syntax for '{name}': {value}"
    ))
}

fn parse_toml_lint_level(value: &str, line_no: usize) -> Result<String, String> {
    if value.starts_with('"') || value.starts_with('\'') {
        return parse_toml_string(value, line_no);
    }
    if value.starts_with('{') && value.ends_with('}') {
        let inner = &value[1..value.len() - 1];
        for part in split_top_level(inner, ',') {
            let trimmed = part.trim();
            if let Some((raw_k, raw_v)) = trimmed.split_once('=')
                && unquote_toml_key(raw_k.trim()) == "level"
            {
                return parse_toml_string(raw_v.trim(), line_no);
            }
        }
    }
    Err(format!(
        "Cargo.toml line {line_no}: unsupported lint value '{value}'"
    ))
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;

    for (byte_index, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '#' => return &line[..byte_index],
                _ => {}
            }
        }
    }

    line
}

fn unquote_toml_key(raw: &str) -> String {
    if raw.len() >= 2
        && ((raw.starts_with('"') && raw.ends_with('"'))
            || (raw.starts_with('\'') && raw.ends_with('\'')))
    {
        raw[1..raw.len() - 1].to_string()
    } else {
        raw.to_string()
    }
}

fn parse_toml_string(raw: &str, line_no: usize) -> Result<String, String> {
    if let Some(rest) = raw.strip_prefix('"')
        && let Some(inner) = rest.strip_suffix('"')
    {
        return Ok(inner.replace("\\\"", "\"").replace("\\\\", "\\"));
    }
    if let Some(rest) = raw.strip_prefix('\'')
        && let Some(inner) = rest.strip_suffix('\'')
    {
        return Ok(inner.to_string());
    }
    Err(format!(
        "Cargo.toml line {line_no}: expected string literal, got '{raw}'"
    ))
}

fn parse_toml_bool(raw: &str, line_no: usize) -> Result<bool, String> {
    match raw {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(format!(
            "Cargo.toml line {line_no}: expected boolean, got '{raw}'"
        )),
    }
}

fn parse_toml_string_array(raw: &str, line_no: usize) -> Result<Vec<String>, String> {
    let Some(rest) = raw.strip_prefix('[') else {
        return Err(format!(
            "Cargo.toml line {line_no}: expected array starting with '['"
        ));
    };
    let Some(inner) = rest.strip_suffix(']') else {
        return Err(format!(
            "Cargo.toml line {line_no}: expected array ending with ']'"
        ));
    };

    let mut items = Vec::new();
    for part in split_top_level(inner, ',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        items.push(parse_toml_string(trimmed, line_no)?);
    }
    Ok(items)
}

fn split_top_level(input: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut bracket_depth: usize = 0;
    let mut brace_depth: usize = 0;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;

    for (idx, ch) in input.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        match ch {
            '"' => in_double = true,
            '\'' => in_single = true,
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            '{' => brace_depth += 1,
            '}' => brace_depth = brace_depth.saturating_sub(1),
            c if c == separator && bracket_depth == 0 && brace_depth == 0 => {
                parts.push(&input[start..idx]);
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }

    parts.push(&input[start..]);
    parts
}

fn count_tests_in_source(source: &str) -> usize {
    let chars: Vec<char> = source.chars().collect();
    let mut index = 0;
    let mut prev_was_ident_continue = false;
    let mut count = 0;

    while let Some(&ch) = chars.get(index) {
        if !prev_was_ident_continue
            && let Some((prefix_len, hashes)) = raw_string_prefix(&chars, index)
        {
            index += prefix_len;
            skip_raw_string(&chars, &mut index, hashes);
            prev_was_ident_continue = false;
            continue;
        }

        if ch == '"' {
            index += 1;
            skip_quoted_string(&chars, &mut index);
            prev_was_ident_continue = false;
            continue;
        }

        if ch == '\'' {
            skip_char_or_lifetime(&chars, &mut index);
            prev_was_ident_continue = false;
            continue;
        }

        if ch == '/' && chars.get(index + 1) == Some(&'/') {
            while let Some(&next) = chars.get(index) {
                index += 1;
                if next == '\n' {
                    break;
                }
            }
            prev_was_ident_continue = false;
            continue;
        }

        if ch == '/' && chars.get(index + 1) == Some(&'*') {
            index += 2;
            let mut depth: usize = 1;
            while depth > 0 && index < chars.len() {
                if chars.get(index) == Some(&'/') && chars.get(index + 1) == Some(&'*') {
                    index += 2;
                    depth += 1;
                } else if chars.get(index) == Some(&'*') && chars.get(index + 1) == Some(&'/') {
                    index += 2;
                    depth -= 1;
                } else {
                    index += 1;
                }
            }
            prev_was_ident_continue = false;
            continue;
        }

        if ch == '#'
            && chars.get(index + 1) == Some(&'[')
            && let Some((attr_body, next_index)) = read_attribute_body(&chars, index + 2)
        {
            if is_test_attribute(&attr_body) {
                count += 1;
            }
            index = next_index;
            prev_was_ident_continue = false;
            continue;
        }

        index += 1;
        prev_was_ident_continue = ch == '_' || ch.is_alphanumeric();
    }

    count
}

fn read_attribute_body(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut index = start;
    let mut depth: usize = 1;
    let mut body = String::new();

    while let Some(&ch) = chars.get(index) {
        if ch == '"' {
            body.push(ch);
            index += 1;
            while let Some(&inner) = chars.get(index) {
                body.push(inner);
                index += 1;
                if inner == '\\'
                    && let Some(&escaped) = chars.get(index)
                {
                    body.push(escaped);
                    index += 1;
                } else if inner == '"' {
                    break;
                }
            }
            continue;
        }
        if ch == '[' {
            depth += 1;
        } else if ch == ']' {
            depth -= 1;
            if depth == 0 {
                return Some((body, index + 1));
            }
        }
        body.push(ch);
        index += 1;
    }

    None
}

fn is_test_attribute(attr_body: &str) -> bool {
    let trimmed = attr_body.trim();
    let head = trimmed
        .split_once('(')
        .map_or(trimmed, |(before, _)| before.trim());
    let normalized: String = head.chars().filter(|ch| !ch.is_whitespace()).collect();
    matches!(
        normalized.as_str(),
        "test" | "tokio::test" | "core::prelude::v1::test" | "std::prelude::v1::test"
    )
}

fn raw_string_prefix(chars: &[char], start: usize) -> Option<(usize, usize)> {
    let after_prefix = match chars.get(start) {
        Some('r') => start + 1,
        Some('b' | 'c') if chars.get(start + 1) == Some(&'r') => start + 2,
        _ => return None,
    };

    let mut hashes = 0;
    while chars.get(after_prefix + hashes) == Some(&'#') {
        hashes += 1;
    }

    if chars.get(after_prefix + hashes) == Some(&'"') {
        Some(((after_prefix - start) + hashes + 1, hashes))
    } else {
        None
    }
}

fn skip_raw_string(chars: &[char], index: &mut usize, hashes: usize) {
    while let Some(&ch) = chars.get(*index) {
        *index += 1;
        if ch == '"' && (0..hashes).all(|offset| chars.get(*index + offset) == Some(&'#')) {
            *index += hashes;
            break;
        }
    }
}

fn skip_quoted_string(chars: &[char], index: &mut usize) {
    while let Some(&ch) = chars.get(*index) {
        *index += 1;
        if ch == '\\' {
            if *index < chars.len() {
                *index += 1;
            }
        } else if ch == '"' {
            break;
        }
    }
}

fn skip_char_or_lifetime(chars: &[char], index: &mut usize) {
    match chars.get(*index + 1) {
        Some(&'\\') => {
            *index = (*index + 3).min(chars.len());
            while let Some(&next) = chars.get(*index) {
                if next == '\n' || next == '\r' {
                    break;
                }
                *index += 1;
                if next == '\'' {
                    break;
                }
            }
        }
        Some(&next)
            if next != '\''
                && next != '\n'
                && next != '\r'
                && chars.get(*index + 2) == Some(&'\'') =>
        {
            *index += 3;
        }
        _ => {
            *index += 1;
        }
    }
}

fn render_impact_yaml(snapshot: &ImpactSnapshot) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "schema_version: {}", snapshot.schema_version);

    let _ = writeln!(out, "package:");
    let _ = writeln!(out, "  name: {}", yaml_scalar(&snapshot.package.name));
    let _ = writeln!(out, "  version: {}", yaml_scalar(&snapshot.package.version));
    let _ = writeln!(out, "  edition: {}", yaml_scalar(&snapshot.package.edition));

    let _ = writeln!(out, "http_api:");
    let _ = writeln!(out, "  auth: {}", yaml_scalar(&snapshot.http_api.auth));
    let _ = writeln!(
        out,
        "  max_request_body_bytes: {}",
        snapshot.http_api.max_request_body_bytes
    );
    if snapshot.http_api.routes.is_empty() {
        let _ = writeln!(out, "  routes: []");
    } else {
        let _ = writeln!(out, "  routes:");
        for route in &snapshot.http_api.routes {
            let _ = writeln!(out, "    - method: {}", yaml_scalar(&route.method));
            let _ = writeln!(out, "      path: {}", yaml_scalar(&route.path));
        }
    }
    if snapshot.http_api.error_codes.is_empty() {
        let _ = writeln!(out, "  error_codes: []");
    } else {
        let _ = writeln!(out, "  error_codes:");
        for error in &snapshot.http_api.error_codes {
            let _ = writeln!(out, "    - code: {}", yaml_scalar(&error.code));
            let _ = writeln!(out, "      status: {}", error.status);
        }
    }

    let _ = writeln!(out, "discord:");
    if snapshot.discord.slash_commands.is_empty() {
        let _ = writeln!(out, "  slash_commands: []");
    } else {
        let _ = writeln!(out, "  slash_commands:");
        for command in &snapshot.discord.slash_commands {
            let _ = writeln!(out, "    - name: {}", yaml_scalar(&command.name));
            if command.options.is_empty() {
                let _ = writeln!(out, "      options: []");
            } else {
                let _ = writeln!(out, "      options:");
                for option in &command.options {
                    let _ = writeln!(out, "        - name: {}", yaml_scalar(&option.name));
                    let _ = writeln!(out, "          kind: {}", yaml_scalar(&option.kind));
                    let _ = writeln!(out, "          required: {}", option.required);
                }
            }
        }
    }

    let _ = writeln!(out, "state:");
    write_string_list(
        &mut out,
        2,
        "bot_status_fields",
        &snapshot.state.bot_status_fields,
    );
    write_string_list(
        &mut out,
        2,
        "discord_connection_states",
        &snapshot.state.discord_connection_states,
    );
    write_string_list(
        &mut out,
        2,
        "playback_states",
        &snapshot.state.playback_states,
    );
    write_string_list(
        &mut out,
        2,
        "voice_channel_kinds",
        &snapshot.state.voice_channel_kinds,
    );

    let _ = writeln!(out, "guardrails:");
    let _ = writeln!(
        out,
        "  build_script: {}",
        yaml_scalar(&snapshot.guardrails.build_script)
    );
    let _ = writeln!(
        out,
        "  unsafe_code: {}",
        yaml_scalar(&snapshot.guardrails.unsafe_code)
    );
    let _ = writeln!(
        out,
        "  zero_rust_comments: {}",
        snapshot.guardrails.zero_rust_comments
    );
    write_string_map(&mut out, 2, "rust_lints", &snapshot.guardrails.rust_lints);
    write_string_map(
        &mut out,
        2,
        "clippy_lints",
        &snapshot.guardrails.clippy_lints,
    );

    let _ = writeln!(out, "dependencies:");
    write_dependency_list(&mut out, "direct", &snapshot.dependencies.direct);
    write_dependency_list(&mut out, "dev", &snapshot.dependencies.dev);
    write_dependency_list(&mut out, "build", &snapshot.dependencies.build);

    write_string_list(&mut out, 0, "source_modules", &snapshot.source_modules);

    let _ = writeln!(out, "tests:");
    let _ = writeln!(out, "  total: {}", snapshot.tests.total);
    let _ = writeln!(out, "  unit_total: {}", snapshot.tests.unit_total);
    let _ = writeln!(
        out,
        "  integration_total: {}",
        snapshot.tests.integration_total
    );
    if snapshot.tests.suites.is_empty() {
        let _ = writeln!(out, "  suites: []");
    } else {
        let _ = writeln!(out, "  suites:");
        for suite in &snapshot.tests.suites {
            let _ = writeln!(out, "    - path: {}", yaml_scalar(&suite.path));
            let _ = writeln!(out, "      kind: {}", yaml_scalar(suite.kind));
            let _ = writeln!(out, "      count: {}", suite.count);
        }
    }

    out
}

fn write_string_list(out: &mut String, indent: usize, key: &str, items: &[String]) {
    let pad = " ".repeat(indent);
    if items.is_empty() {
        let _ = writeln!(out, "{pad}{key}: []");
        return;
    }
    let _ = writeln!(out, "{pad}{key}:");
    for item in items {
        let _ = writeln!(out, "{pad}  - {}", yaml_scalar(item));
    }
}

fn write_string_map(out: &mut String, indent: usize, key: &str, map: &BTreeMap<String, String>) {
    let pad = " ".repeat(indent);
    if map.is_empty() {
        let _ = writeln!(out, "{pad}{key}: {{}}");
        return;
    }
    let _ = writeln!(out, "{pad}{key}:");
    for (k, v) in map {
        let _ = writeln!(out, "{pad}  {k}: {}", yaml_scalar(v));
    }
}

fn write_dependency_list(out: &mut String, key: &str, deps: &[DependencySurface]) {
    if deps.is_empty() {
        let _ = writeln!(out, "  {key}: []");
        return;
    }
    let _ = writeln!(out, "  {key}:");
    for dep in deps {
        let _ = writeln!(out, "    - name: {}", yaml_scalar(&dep.name));
        let _ = writeln!(out, "      version: {}", yaml_scalar(&dep.version));
        let _ = writeln!(out, "      default_features: {}", dep.default_features);
        write_string_list(out, 6, "features", &dep.features);
    }
}

fn yaml_scalar(value: &str) -> String {
    if value.is_empty()
        || value.trim() != value
        || is_yaml_reserved_word(value)
        || looks_like_yaml_number(value)
        || value.chars().any(needs_yaml_quoting)
    {
        let mut quoted = String::with_capacity(value.len() + 2);
        quoted.push('"');
        for ch in value.chars() {
            match ch {
                '\\' => quoted.push_str("\\\\"),
                '"' => quoted.push_str("\\\""),
                '\n' => quoted.push_str("\\n"),
                '\r' => quoted.push_str("\\r"),
                '\t' => quoted.push_str("\\t"),
                other => quoted.push(other),
            }
        }
        quoted.push('"');
        quoted
    } else {
        value.to_string()
    }
}

fn is_yaml_reserved_word(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "true" | "false" | "null" | "~" | "yes" | "no" | "on" | "off"
    )
}

fn looks_like_yaml_number(value: &str) -> bool {
    let first = value.chars().next();
    matches!(first, Some('0'..='9' | '+' | '-' | '.'))
        && value
            .chars()
            .all(|ch| ch.is_ascii_digit() || matches!(ch, '.' | '+' | '-' | '_' | 'e' | 'E'))
}

fn needs_yaml_quoting(ch: char) -> bool {
    matches!(
        ch,
        ':' | '#'
            | '['
            | ']'
            | '{'
            | '}'
            | ','
            | '&'
            | '*'
            | '!'
            | '|'
            | '>'
            | '\''
            | '"'
            | '%'
            | '@'
            | '`'
            | '?'
            | '\n'
            | '\r'
            | '\t'
    )
}

fn sync_snapshot_file(
    path: &Path,
    expected_yaml: &str,
    update: bool,
) -> Result<SnapshotSyncOutcome, SnapshotSyncError> {
    if update {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                SnapshotSyncError::Io(format!(
                    "failed to create directory {}: {error}",
                    parent.display()
                ))
            })?;
        }
        fs::write(path, expected_yaml.as_bytes()).map_err(|error| {
            SnapshotSyncError::Io(format!("failed to write {}: {error}", path.display()))
        })?;
        let written = fs::read_to_string(path).map_err(|error| {
            SnapshotSyncError::Io(format!("failed to read back {}: {error}", path.display()))
        })?;
        if written.contains('\r') {
            return Err(SnapshotSyncError::CrlfLineEndings(path.to_path_buf()));
        }
        if written != expected_yaml {
            return Err(SnapshotSyncError::Mismatch {
                path: path.to_path_buf(),
                diff: format_line_diff(&written, expected_yaml),
            });
        }
        return Ok(SnapshotSyncOutcome::Updated);
    }

    let committed = fs::read_to_string(path).map_err(|error| {
        SnapshotSyncError::Io(format!(
            "failed to read {} ({error}); run `{UPDATE_ENV_VAR}=1 cargo test --test impact` to create it",
            path.display()
        ))
    })?;

    if committed.contains('\r') {
        return Err(SnapshotSyncError::CrlfLineEndings(path.to_path_buf()));
    }

    if committed == expected_yaml {
        Ok(SnapshotSyncOutcome::Matched)
    } else {
        Err(SnapshotSyncError::Mismatch {
            path: path.to_path_buf(),
            diff: format_line_diff(&committed, expected_yaml),
        })
    }
}

fn format_line_diff(committed: &str, live: &str) -> String {
    let old_lines: Vec<&str> = committed.lines().collect();
    let new_lines: Vec<&str> = live.lines().collect();
    let max_len = old_lines.len().max(new_lines.len());
    let mut output = String::new();
    let _ = writeln!(output, "--- committed");
    let _ = writeln!(output, "+++ live");

    let mut shown = 0;
    for index in 0..max_len {
        let old = old_lines.get(index).copied();
        let new = new_lines.get(index).copied();
        if old != new {
            if let Some(line) = old {
                let _ = writeln!(output, "-{:>4} | {line}", index + 1);
            }
            if let Some(line) = new {
                let _ = writeln!(output, "+{:>4} | {line}", index + 1);
            }
            shown += 1;
            if shown >= 40 {
                let _ = writeln!(output, "... diff truncated after 40 differing lines");
                break;
            }
        }
    }

    output
}

#[test]
fn impact_snapshot_matches_live_surface() {
    let root = manifest_root();
    let snapshot = collect_live_snapshot(&root).expect("collect live Zebot impact snapshot");
    let rendered = render_impact_yaml(&snapshot);
    let snapshot_path = root.join(IMPACT_SNAPSHOT_REL_PATH);
    let update = env::var(UPDATE_ENV_VAR).as_deref() == Ok("1");

    let failure_message = match sync_snapshot_file(&snapshot_path, &rendered, update) {
        Ok(SnapshotSyncOutcome::Matched | SnapshotSyncOutcome::Updated) => None,
        Err(SnapshotSyncError::Io(message)) => Some(message),
        Err(SnapshotSyncError::CrlfLineEndings(path)) => Some(format!(
            "{} contains CRLF line endings; run `{UPDATE_ENV_VAR}=1 cargo test --test impact` to normalize to LF",
            path.display()
        )),
        Err(SnapshotSyncError::Mismatch { path, diff }) => Some(format!(
            "{} drifted from live Zebot surface.\nRun `{UPDATE_ENV_VAR}=1 cargo test --test impact` to update it.\n\n{diff}",
            path.display()
        )),
    };
    assert!(
        failure_message.is_none(),
        "{}",
        failure_message.unwrap_or_default()
    );
}

#[test]
fn impact_snapshot_generation_is_deterministic_with_lf_endings() {
    let root = manifest_root();
    let first = render_impact_yaml(&collect_live_snapshot(&root).expect("first live snapshot"));
    let second = render_impact_yaml(&collect_live_snapshot(&root).expect("second live snapshot"));

    assert_eq!(first, second);
    assert!(!first.contains('\r'));
    assert!(first.ends_with('\n'));
    assert!(first.contains("schema_version: 1\n"));
    assert!(first.contains("unsafe_code: forbid\n"));
    assert!(first.contains("zero_rust_comments: true\n"));
}

#[test]
fn sync_snapshot_file_supports_reversible_update_and_check_cycle() {
    let temp = TempImpactDir::create("reversible-sync").expect("create temp impact directory");
    let target = temp.path().join("impact").join("surface.yaml");

    let baseline = "schema_version: 1\npackage:\n  name: zebot\n";
    let updated = "schema_version: 1\npackage:\n  name: zebot\n  version: \"0.2.0\"\n";

    assert_eq!(
        sync_snapshot_file(&target, baseline, true),
        Ok(SnapshotSyncOutcome::Updated)
    );
    assert_eq!(
        sync_snapshot_file(&target, baseline, false),
        Ok(SnapshotSyncOutcome::Matched)
    );

    let drift = sync_snapshot_file(&target, updated, false);
    assert!(matches!(drift, Err(SnapshotSyncError::Mismatch { .. })));

    assert_eq!(
        sync_snapshot_file(&target, updated, true),
        Ok(SnapshotSyncOutcome::Updated)
    );
    assert_eq!(
        sync_snapshot_file(&target, updated, false),
        Ok(SnapshotSyncOutcome::Matched)
    );

    assert_eq!(
        sync_snapshot_file(&target, baseline, true),
        Ok(SnapshotSyncOutcome::Updated)
    );
    assert_eq!(
        sync_snapshot_file(&target, baseline, false),
        Ok(SnapshotSyncOutcome::Matched)
    );

    fs::write(&target, "schema_version: 1\r\n").expect("write CRLF fixture");
    assert_eq!(
        sync_snapshot_file(&target, "schema_version: 1\n", false),
        Err(SnapshotSyncError::CrlfLineEndings(target.clone()))
    );
}

#[test]
fn cargo_toml_parser_extracts_dependencies_and_lints_accurately() {
    let sample = concat!(
        "[package]\n",
        "name = \"zebot\"\n",
        "version = \"0.1.0\"\n",
        "edition = \"2024\"\n",
        "build = \"build.rs\"\n",
        "\n",
        "[dependencies]\n",
        "http = \"1\" # trailing comment\n",
        "tokio = { version = \"1\", default-features = false, features = [\"time\", \"macros\"] }\n",
        "\n",
        "[dev-dependencies]\n",
        "wiremock = { version = \"0.6\", features = [\"http1\"] }\n",
        "\n",
        "[lints.rust]\n",
        "unsafe_code = \"forbid\"\n",
        "\n",
        "[lints.clippy]\n",
        "unwrap_used = { level = \"deny\", priority = -1 }\n",
    );

    let parsed = parse_cargo_toml(sample).expect("parse sample Cargo.toml");
    assert_eq!(parsed.package_name, "zebot");
    assert_eq!(parsed.package_version, "0.1.0");
    assert_eq!(parsed.package_edition, "2024");
    assert_eq!(parsed.package_build, "build.rs");
    assert_eq!(parsed.dependencies.len(), 2);
    assert_eq!(
        parsed.dependencies[0],
        DependencySurface {
            name: "http".to_string(),
            version: "1".to_string(),
            default_features: true,
            features: Vec::new(),
        }
    );
    assert_eq!(
        parsed.dependencies[1],
        DependencySurface {
            name: "tokio".to_string(),
            version: "1".to_string(),
            default_features: false,
            features: vec!["macros".to_string(), "time".to_string()],
        }
    );
    assert_eq!(parsed.dev_dependencies.len(), 1);
    assert_eq!(parsed.dev_dependencies[0].name, "wiremock");
    assert_eq!(
        parsed.rust_lints.get("unsafe_code").map(String::as_str),
        Some("forbid")
    );
    assert_eq!(
        parsed.clippy_lints.get("unwrap_used").map(String::as_str),
        Some("deny")
    );
}

#[test]
fn test_counter_counts_sync_and_async_tests_and_ignores_string_literals() {
    let sample = concat!(
        "const FAKE: &str = \"#[test]\\n#[tokio::test]\\n\";\n",
        "const RAW_FAKE: &str = r#\"#[test] fn ignored() {}\"#;\n",
        "#[test]\n",
        "fn first() {}\n",
        "#[tokio::test]\n",
        "async fn second() {}\n",
        "#[tokio::test(flavor = \"multi_thread\", worker_threads = 2)]\n",
        "async fn third() {}\n",
    );

    assert_eq!(count_tests_in_source(sample), 3);
}

#[test]
fn authoritative_api_and_state_metadata_has_no_duplicates() {
    let mut seen_routes = BTreeSet::new();
    for route in API_ROUTES {
        assert!(
            seen_routes.insert((route.method, route.path)),
            "duplicate route {} {}",
            route.method,
            route.path
        );
    }

    let mut seen_codes = BTreeSet::new();
    for code in ApiErrorCode::ALL {
        assert!(
            seen_codes.insert(code.as_str()),
            "duplicate API error code {}",
            code.as_str()
        );
        assert!((400..600).contains(&code.status_code()));
    }

    let mut seen_discord = BTreeSet::new();
    for state in DiscordConnectionState::ALL {
        assert!(seen_discord.insert(state.as_str()));
    }

    let mut seen_playback = BTreeSet::new();
    for state in PlaybackState::ALL {
        assert!(seen_playback.insert(state.as_str()));
    }

    let mut seen_kinds = BTreeSet::new();
    for kind in VoiceChannelKind::ALL {
        assert!(seen_kinds.insert(kind.as_str()));
    }
}
