use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet, VecDeque, hash_map::DefaultHasher},
    fs::{self, File},
    hash::{Hash, Hasher},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use eframe::egui::{
    self, Align, Color32, ColorImage, CornerRadius, CursorIcon, Frame, Id, Label, Layout, Margin,
    OpenUrl, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, TextWrapMode,
    TextureHandle, TextureOptions, Ui, UiBuilder, pos2, vec2,
};
use serde::{Deserialize, Deserializer, Serialize};

use crate::{
    app::{ButtonKind, action_button, action_button_size, pill_badge, settings_card_frame},
    browse::{
        CoverState, NexusModVersion, cover_uv, fetch_nexus_mod_cover, fetch_nexus_mod_versions,
        small_button,
    },
    config, icons,
    localize::LocalizationTarget,
    theme,
};

const STORE_FILE: &str = "mods.json";
const LIBRARY_DIR_NAME: &str = "Mods";
const MANIFEST_FILE: &str = "manifest.json";
const MAX_ARCHIVE_ENTRIES: usize = 50_000;
const MAX_EXTRACTED_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_BACKUP_ENTRIES: usize = 200_000;
const MAX_BACKUP_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const BACKUP_FORMAT: &str = "lmm-mod-library-backup";
const BACKUP_VERSION: u32 = 1;
const BACKUP_MANIFEST_FILE: &str = "lmm-library-backup.json";
const MOD_COVER_CACHE_CAPACITY: usize = 48;
const MOD_COVER_MAX_ACTIVE: usize = 4;
const MOD_GRID_GAP: f32 = 16.0;
const MOD_COVER_ASPECT: f32 = 16.0 / 9.0;
const MOD_SEARCH_HEIGHT: f32 = 38.0;
const MOD_SEARCH_HINT: &str = "搜索模组名称、作者或 UniqueID…";
const MOD_SEARCH_EXTRA_WIDTH: f32 = 24.0;
const MODS_SEARCH_CLEAR_BUTTON_ID: &str = "mods_search_clear_button";
const MODS_EMPTY_SEARCH_CLEAR_BUTTON_ID: &str = "mods_search_empty_clear_button";
const MODS_IMPORT_LOCAL_BUTTON_ID: &str = "mods_import_local_button";
const MODS_ENABLE_ALL_BUTTON_ID: &str = "mods_enable_all_button";
const MODS_DISABLE_ALL_BUTTON_ID: &str = "mods_disable_all_button";
const MODS_CHECK_UPDATES_BUTTON_ID: &str = "mods_check_updates_button";
const UPDATE_CHECK_BATCH_SIZE: usize = 50;
pub(crate) const MODS_SEARCH_INPUT_ID: &str = "mods_search_input";

fn store_version() -> u32 {
    1
}

fn initial_next_id() -> u64 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ModComponent {
    relative_dir: String,
    name: String,
    version: String,
    author: String,
    unique_id: String,
    #[serde(default)]
    link_name: Option<String>,
    #[serde(default)]
    nexus_mod_id: Option<u64>,
    #[serde(default)]
    required_dependencies: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ModPackage {
    id: u64,
    name: String,
    version: String,
    author: String,
    source_archive: String,
    #[serde(default)]
    previous_source_archives: Vec<String>,
    components: Vec<ModComponent>,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    deployed_mods_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ModStore {
    #[serde(default = "store_version")]
    version: u32,
    #[serde(default = "initial_next_id")]
    next_id: u64,
    #[serde(default)]
    packages: Vec<ModPackage>,
}

impl Default for ModStore {
    fn default() -> Self {
        Self {
            version: store_version(),
            next_id: initial_next_id(),
            packages: Vec::new(),
        }
    }
}

impl ModStore {
    fn normalize(&mut self) -> Result<(), String> {
        if self.version != store_version() {
            return Err(format!("不支持的模组库记录版本：{}。", self.version));
        }
        let highest = self
            .packages
            .iter()
            .map(|package| package.id)
            .max()
            .unwrap_or(0);
        if self.next_id <= highest {
            self.next_id = highest.saturating_add(1);
        }
        Ok(())
    }
}

struct BulkToggleResult {
    changed: usize,
    failures: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BackupPackage {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    source_archive: String,
    #[serde(default)]
    previous_source_archives: Vec<String>,
    #[serde(default)]
    components: Vec<ModComponent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BackupManifest {
    format: String,
    #[serde(default)]
    version: u32,
    #[serde(default)]
    exported_at_unix: u64,
    #[serde(default)]
    packages: Vec<BackupPackage>,
}

#[derive(Debug, Clone)]
pub(crate) struct BackupExportReport {
    pub(crate) package_count: usize,
    pub(crate) file_count: usize,
    pub(crate) bytes: u64,
    pub(crate) path: PathBuf,
}

#[derive(Debug, Clone)]
pub(crate) struct BackupConflict {
    pub(crate) name: String,
    pub(crate) reason: String,
}

#[derive(Debug, Clone)]
pub(crate) struct BackupImportReport {
    pub(crate) total: usize,
    pub(crate) imported: usize,
    pub(crate) skipped: usize,
    pub(crate) conflicts: Vec<BackupConflict>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ImportOutcome {
    name: String,
    version: String,
    updated: bool,
    warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BackupPackageOption {
    pub(crate) id: u64,
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) author: String,
}

#[derive(Debug, Clone)]
struct PendingArchive {
    path: PathBuf,
    file_name: String,
    size: u64,
}

#[derive(Debug, Clone, Deserialize)]
struct SmapiManifest {
    #[serde(rename = "Name", alias = "name", default)]
    name: String,
    #[serde(rename = "Author", alias = "author", default)]
    author: String,
    #[serde(rename = "Version", alias = "version", default)]
    version: String,
    #[serde(
        rename = "UniqueID",
        alias = "UniqueId",
        alias = "uniqueId",
        alias = "uniqueid",
        alias = "uniqueID",
        alias = "unique_id",
        default
    )]
    unique_id: String,
    #[serde(
        rename = "UpdateKeys",
        alias = "updateKeys",
        default,
        deserialize_with = "deserialize_update_keys"
    )]
    update_keys: Vec<String>,
    #[serde(rename = "EntryDll", alias = "entryDll", default)]
    entry_dll: String,
    #[serde(rename = "Dependencies", alias = "dependencies", default)]
    dependencies: Vec<SmapiDependency>,
    #[serde(rename = "ContentPackFor", alias = "contentPackFor", default)]
    content_pack_for: Option<SmapiContentPackFor>,
}

#[derive(Debug, Clone, Deserialize)]
struct SmapiDependency {
    #[serde(
        rename = "UniqueID",
        alias = "UniqueId",
        alias = "uniqueId",
        alias = "uniqueid",
        alias = "uniqueID",
        alias = "unique_id",
        default
    )]
    unique_id: String,
    #[serde(
        rename = "IsRequired",
        alias = "isRequired",
        alias = "is_required",
        default = "dependency_required_by_default"
    )]
    required: bool,
}

fn dependency_required_by_default() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
struct SmapiContentPackFor {
    #[serde(
        rename = "UniqueID",
        alias = "UniqueId",
        alias = "uniqueId",
        alias = "uniqueid",
        alias = "uniqueID",
        alias = "unique_id",
        default
    )]
    unique_id: String,
}

fn required_dependency_ids(manifest: &SmapiManifest) -> Vec<String> {
    let mut dependencies = Vec::new();
    for dependency in &manifest.dependencies {
        if dependency.required && !dependency.unique_id.trim().is_empty() {
            push_unique_dependency(&mut dependencies, dependency.unique_id.trim());
        }
    }
    if let Some(content_pack_for) = &manifest.content_pack_for
        && !content_pack_for.unique_id.trim().is_empty()
    {
        push_unique_dependency(&mut dependencies, content_pack_for.unique_id.trim());
    }
    dependencies
}

fn push_unique_dependency(dependencies: &mut Vec<String>, unique_id: &str) {
    if !dependencies
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(unique_id))
    {
        dependencies.push(unique_id.to_owned());
    }
}

fn is_builtin_dependency(unique_id: &str) -> bool {
    ["SMAPI", "SMAPI.ConsoleCommands", "SMAPI.SaveBackup"]
        .iter()
        .any(|builtin| unique_id.eq_ignore_ascii_case(builtin))
}

fn deserialize_update_keys<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum UpdateKeys {
        Many(Vec<String>),
        One(String),
    }

    Ok(match Option::<UpdateKeys>::deserialize(deserializer)? {
        Some(UpdateKeys::Many(keys)) => keys,
        Some(UpdateKeys::One(key)) => vec![key],
        None => Vec::new(),
    })
}

fn nexus_mod_id_from_update_keys(keys: &[String]) -> Option<u64> {
    keys.iter().find_map(|key| {
        let (provider, value) = key.trim().split_once(':')?;
        if !provider.eq_ignore_ascii_case("nexus") {
            return None;
        }
        let value = value.trim().split(':').next()?;
        value.parse::<u64>().ok().filter(|id| *id > 0)
    })
}

#[derive(Debug)]
struct DiscoveredComponent {
    relative_dir: String,
    manifest: SmapiManifest,
}

struct ModLibrary {
    root: PathBuf,
    library_dir: PathBuf,
    downloads_dir: PathBuf,
    store_path: PathBuf,
    store: ModStore,
}

impl ModLibrary {
    fn load(root: &Path) -> Result<Self, String> {
        let store_path = root.join(STORE_FILE);
        let mut store: ModStore = match fs::read_to_string(&store_path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|error| format!("无法解析 {}：{error}", store_path.display()))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => ModStore::default(),
            Err(error) => {
                return Err(format!("无法读取 {}：{error}", store_path.display()));
            }
        };
        store.normalize()?;
        let mut library = Self {
            root: root.to_path_buf(),
            library_dir: root.join(LIBRARY_DIR_NAME),
            downloads_dir: root.join("Downloads"),
            store_path,
            store,
        };
        library.hydrate_component_metadata();
        Ok(library)
    }

    /// 旧版本导入的模组记录里没有封面和依赖信息，加载时从 manifest.json 补齐。
    fn hydrate_component_metadata(&mut self) {
        let library_dir = self.library_dir.clone();
        let mut changed = false;
        for package in &mut self.store.packages {
            let package_dir = library_dir.join(package.id.to_string());
            for component in &mut package.components {
                let needs_nexus_id = component.nexus_mod_id.is_none();
                let needs_dependencies = component.required_dependencies.is_empty();
                if !needs_nexus_id && !needs_dependencies {
                    continue;
                }
                let directory = if component.relative_dir.is_empty() {
                    package_dir.clone()
                } else {
                    package_dir.join(&component.relative_dir)
                };
                let Ok(Some(manifest_path)) = find_manifest_file(&directory) else {
                    continue;
                };
                let Ok(manifest) = read_smapi_manifest(&manifest_path) else {
                    continue;
                };
                if needs_nexus_id
                    && let Some(id) = nexus_mod_id_from_update_keys(&manifest.update_keys)
                {
                    component.nexus_mod_id = Some(id);
                    changed = true;
                }
                if needs_dependencies {
                    let dependencies = required_dependency_ids(&manifest);
                    if !dependencies.is_empty() {
                        component.required_dependencies = dependencies;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            let _ = self.save_store(&self.store);
        }
    }

    fn save_store(&self, store: &ModStore) -> Result<(), String> {
        fs::create_dir_all(&self.root)
            .map_err(|error| format!("无法创建 LMManager 目录：{error}"))?;
        let data = serde_json::to_vec_pretty(store)
            .map_err(|error| format!("无法生成模组库记录：{error}"))?;
        let temp_path = self.root.join(format!(".mods.json.tmp-{}", next_nonce()));
        fs::write(&temp_path, data).map_err(|error| format!("无法写入模组库临时记录：{error}"))?;
        if let Err(error) = fs::rename(&temp_path, &self.store_path) {
            let _ = fs::remove_file(&temp_path);
            return Err(format!("无法保存模组库记录：{error}"));
        }
        Ok(())
    }

    fn pending_archives(&self) -> Result<Vec<PendingArchive>, String> {
        let entries = match fs::read_dir(&self.downloads_dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(format!(
                    "无法读取下载文件夹 {}：{error}",
                    self.downloads_dir.display()
                ));
            }
        };
        let mut archives = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(file_name) = path
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
            else {
                continue;
            };
            if !Path::new(&file_name)
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
            {
                continue;
            }
            if self
                .store
                .packages
                .iter()
                .any(|package| package_has_source_archive(package, &file_name))
            {
                continue;
            }
            let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
            archives.push(PendingArchive {
                path,
                file_name,
                size,
            });
        }
        archives.sort_by(|left, right| {
            left.file_name
                .to_lowercase()
                .cmp(&right.file_name.to_lowercase())
        });
        Ok(archives)
    }

    fn import_archive(&mut self, archive_path: &Path) -> Result<ImportOutcome, String> {
        let archive_path = fs::canonicalize(archive_path)
            .map_err(|error| format!("无法找到模组压缩包：{error}"))?;
        if !archive_path.is_file() {
            return Err("模组压缩包不是文件。".to_owned());
        }
        let source_archive = archive_path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| "无法读取模组压缩包名称。".to_owned())?
            .to_owned();
        if self
            .store
            .packages
            .iter()
            .any(|package| package_has_source_archive(package, &source_archive))
        {
            return Err(format!("“{source_archive}”已经导入模组库。"));
        }

        fs::create_dir_all(&self.library_dir)
            .map_err(|error| format!("无法创建模组库目录：{error}"))?;
        let mut id = self.store.next_id.max(1);
        while self.library_dir.join(id.to_string()).exists() {
            id = id.saturating_add(1);
        }
        let staging = self
            .library_dir
            .join(format!(".import-{id}-{}", next_nonce()));
        let result = (|| -> Result<ImportOutcome, String> {
            let mut package = build_import_package(&archive_path, &staging, id, &source_archive)?;
            let archive_ids: HashSet<String> = package
                .components
                .iter()
                .map(|component| component.unique_id.to_ascii_lowercase())
                .collect();
            let matching_indices: Vec<usize> = self
                .store
                .packages
                .iter()
                .enumerate()
                .filter(|(_, existing)| {
                    existing.components.iter().any(|component| {
                        archive_ids.contains(&component.unique_id.to_ascii_lowercase())
                    })
                })
                .map(|(index, _)| index)
                .collect();

            if !matching_indices.is_empty() {
                let same_components = matching_indices.len() == 1
                    && self.store.packages[matching_indices[0]].components.len()
                        == package.components.len()
                    && self.store.packages[matching_indices[0]]
                        .components
                        .iter()
                        .all(|component| {
                            archive_ids.contains(&component.unique_id.to_ascii_lowercase())
                        });
                if !same_components {
                    let error = if matching_indices.len() == 1 {
                        let existing = &self.store.packages[matching_indices[0]];
                        format!(
                            "压缩包与模组库中的“{}”只有部分 UniqueID 相同，无法安全地作为更新导入。请先关闭并移除旧版本，再导入新压缩包。",
                            existing.name
                        )
                    } else {
                        "压缩包包含多个已安装模组包的 UniqueID，无法作为单个更新导入。请先关闭并移除相关旧版本，再导入新压缩包。".to_owned()
                    };
                    return Err(error);
                }

                let index = matching_indices[0];
                let old_package = self.store.packages[index].clone();
                match compare_installed_with_nexus(&old_package.version, &package.version) {
                    VersionComparison::NexusNewer => {}
                    VersionComparison::Same => {
                        return Err(format!(
                            "模组库中已存在“{}”的相同版本 {}。如需重新安装，请先在管理页关闭并移除旧版本。",
                            old_package.name, package.version
                        ));
                    }
                    VersionComparison::LocalNewer => {
                        return Err(format!(
                            "新压缩包版本 {} 低于已安装版本 {}，已取消更新。请先移除旧版本，或导入较新的模组包。",
                            package.version, old_package.version
                        ));
                    }
                    VersionComparison::Unknown => {
                        return Err(format!(
                            "无法比较已安装版本 {} 与新压缩包版本 {}，已取消自动更新。请确认版本号，或先关闭并移除旧版本后再导入。",
                            old_package.version, package.version
                        ));
                    }
                }
                if game_process_running() {
                    return Err(
                        "检测到星露谷或 SMAPI 正在运行。请先关闭游戏，再导入模组更新。".to_owned(),
                    );
                }

                let mut layout_changed = false;
                for old_component in &old_package.components {
                    let Some(new_component) = package.components.iter_mut().find(|component| {
                        component
                            .unique_id
                            .eq_ignore_ascii_case(&old_component.unique_id)
                    }) else {
                        return Err(format!(
                            "新压缩包缺少旧版本组件“{}”，无法自动更新。",
                            old_component.name
                        ));
                    };
                    if new_component.relative_dir != old_component.relative_dir {
                        layout_changed = true;
                    }
                    new_component.link_name = old_component.link_name.clone();
                }
                if layout_changed && old_package.enabled {
                    return Err(format!(
                        "“{}”的新版本更改了组件目录结构。请先在管理页关闭该模组的开关，再重新导入更新。",
                        old_package.name
                    ));
                }

                let mut previous = old_package.previous_source_archives.clone();
                if !old_package.source_archive.trim().is_empty()
                    && !old_package
                        .source_archive
                        .eq_ignore_ascii_case(&source_archive)
                    && !previous
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(&old_package.source_archive))
                {
                    previous.push(old_package.source_archive.clone());
                }
                package.id = old_package.id;
                package.enabled = old_package.enabled;
                package.deployed_mods_dir = old_package.deployed_mods_dir.clone();
                package.previous_source_archives = previous;

                preserve_update_user_files(&self.library_dir, &old_package, &staging, &package)
                    .map_err(|error| format!("无法保留已有配置或中文译文，已取消更新：{error}"))?;

                let final_dir = self.library_dir.join(old_package.id.to_string());
                if !final_dir.is_dir() {
                    return Err(format!(
                        "模组库中缺少旧版本的目录 {}，无法替换。请先移除旧版本后再导入。",
                        final_dir.display()
                    ));
                }
                let backup_dir = self.library_dir.join(format!(
                    ".lmm-update-{}-{}",
                    old_package.id,
                    next_nonce()
                ));
                fs::rename(&final_dir, &backup_dir)
                    .map_err(|error| format!("无法备份旧版本目录，已取消更新：{error}"))?;
                if let Err(error) = fs::rename(&staging, &final_dir) {
                    let rollback = fs::rename(&backup_dir, &final_dir);
                    if rollback.is_ok() {
                        return Err(format!("无法把更新移入模组库，已恢复旧版本：{error}"));
                    }
                    return Err(format!(
                        "无法把更新移入模组库：{error}；旧版本临时备份位于 {}，未能自动恢复，请手动处理。",
                        backup_dir.display()
                    ));
                }

                let mut new_store = self.store.clone();
                new_store.packages[index] = package.clone();
                if let Err(error) = self.save_store(&new_store) {
                    let _ = fs::remove_dir_all(&final_dir);
                    let rollback = fs::rename(&backup_dir, &final_dir);
                    if rollback.is_ok() {
                        return Err(format!("保存模组库记录失败，已恢复旧版本：{error}"));
                    }
                    return Err(format!(
                        "保存模组库记录失败：{error}；旧版本临时备份位于 {}，未能自动恢复，请手动处理。",
                        backup_dir.display()
                    ));
                }
                self.store = new_store;
                let warning = if let Err(error) = fs::remove_dir_all(&backup_dir) {
                    Some(format!(
                        "旧版本临时备份未能清理（{}）：{error}",
                        backup_dir.display()
                    ))
                } else {
                    None
                };
                return Ok(ImportOutcome {
                    name: package.name,
                    version: package.version,
                    updated: true,
                    warning,
                });
            }

            let final_dir = self.library_dir.join(package.id.to_string());
            if final_dir.exists() {
                return Err(format!(
                    "模组库目录 {} 已存在，已取消导入。",
                    final_dir.display()
                ));
            }
            fs::rename(&staging, &final_dir)
                .map_err(|error| format!("无法把导入结果移入模组库：{error}"))?;
            let mut new_store = self.store.clone();
            new_store.packages.push(package.clone());
            new_store.next_id = package.id.saturating_add(1);
            if let Err(error) = self.save_store(&new_store) {
                let _ = fs::remove_dir_all(&final_dir);
                return Err(error);
            }
            self.store = new_store;
            Ok(ImportOutcome {
                name: package.name,
                version: package.version,
                updated: false,
                warning: None,
            })
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        result
    }

    fn validate_dependencies(&self, target: &ModPackage) -> Result<(), String> {
        let mut pending_packages = VecDeque::from([target.id]);
        let mut visited_packages = HashSet::new();
        let mut missing_ids = HashSet::new();
        let mut missing = Vec::new();
        let mut disabled_ids = HashSet::new();
        let mut disabled = Vec::new();

        while let Some(package_id) = pending_packages.pop_front() {
            if !visited_packages.insert(package_id) {
                continue;
            }
            let Some(package) = self
                .store
                .packages
                .iter()
                .find(|package| package.id == package_id)
            else {
                continue;
            };
            for component in &package.components {
                for dependency in &component.required_dependencies {
                    let dependency = dependency.trim();
                    if dependency.is_empty() || is_builtin_dependency(dependency) {
                        continue;
                    }
                    let Some(owner) = self.store.packages.iter().find(|candidate| {
                        candidate
                            .components
                            .iter()
                            .any(|component| component.unique_id.eq_ignore_ascii_case(dependency))
                    }) else {
                        if missing_ids.insert(dependency.to_ascii_lowercase()) {
                            missing.push(dependency.to_owned());
                        }
                        continue;
                    };
                    if owner.id == target.id || owner.enabled {
                        pending_packages.push_back(owner.id);
                        continue;
                    }
                    if disabled_ids.insert(dependency.to_ascii_lowercase()) {
                        let dependency_name = owner
                            .components
                            .iter()
                            .find(|component| component.unique_id.eq_ignore_ascii_case(dependency))
                            .map(|component| component.name.trim())
                            .filter(|name| !name.is_empty())
                            .unwrap_or(owner.name.trim());
                        disabled.push(format!("{dependency_name}（{dependency}）"));
                    }
                }
            }
        }

        if missing.is_empty() && disabled.is_empty() {
            return Ok(());
        }
        missing.sort_by_key(|value| value.to_lowercase());
        disabled.sort_by_key(|value| value.to_lowercase());
        let mut reasons = Vec::new();
        if !missing.is_empty() {
            reasons.push(format!("未安装或未导入：{}", missing.join("、")));
        }
        if !disabled.is_empty() {
            reasons.push(format!("已安装但开关未打开：{}", disabled.join("、")));
        }
        Err(format!(
            "无法打开“{}”的开关。前置模组检查未通过：{}。请先在下载页导入缺失的前置模组，再在“管理”页打开前置模组的开关。",
            target.name,
            reasons.join("；")
        ))
    }

    fn enable_package(&mut self, id: u64, game_dir: &Path) -> Result<(), String> {
        if !game_dir.is_dir() {
            return Err("星露谷游戏目录不存在，无法打开模组开关。".to_owned());
        }
        let index = self
            .store
            .packages
            .iter()
            .position(|package| package.id == id)
            .ok_or_else(|| "没有找到这个模组包。".to_owned())?;
        if self.store.packages[index].enabled {
            return Err("这个模组的开关已经打开。".to_owned());
        }
        self.validate_dependencies(&self.store.packages[index])?;
        let mods_dir = game_dir.join("Mods");
        fs::create_dir_all(&mods_dir)
            .map_err(|error| format!("无法创建游戏 Mods 目录：{error}"))?;

        let mut package = self.store.packages[index].clone();
        let package_id = package.id;
        let package_name = package.name.clone();
        let mut used_names = HashSet::new();
        for component in &mut package.components {
            let link_name = match &component.link_name {
                Some(name) => {
                    validate_link_name(name)?;
                    name.clone()
                }
                None => {
                    let base = default_link_name(package_id, &package_name, component);
                    unique_link_name(&base, &used_names)
                }
            };
            if !used_names.insert(link_name.to_ascii_lowercase()) {
                return Err(format!("多个模组组件使用了相同的部署目录名“{link_name}”。"));
            }
            component.link_name = Some(link_name);
        }

        let mut to_create = Vec::new();
        for component in &package.components {
            let link_name = component
                .link_name
                .as_deref()
                .ok_or_else(|| "模组组件缺少部署记录。".to_owned())?;
            let source = component_directory(&self.library_dir, &package, component);
            if !source.is_dir() {
                return Err(format!(
                    "模组库中缺少“{}”的目录：{}",
                    component.name,
                    source.display()
                ));
            }
            let target = mods_dir.join(link_name);
            match fs::symlink_metadata(&target) {
                Ok(_) => {
                    if is_directory_link(&target) && paths_same(&target, &source) {
                        continue;
                    }
                    return Err(format!(
                        "游戏 Mods 中已存在“{link_name}”。为避免覆盖现有内容，已取消打开开关；请先导入或重命名该文件夹。"
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    to_create.push((source, target));
                }
                Err(error) => {
                    return Err(format!("无法检查游戏目录中的“{link_name}”：{error}"));
                }
            }
        }

        let mut created: Vec<PathBuf> = Vec::new();
        for (source, target) in &to_create {
            if let Err(error) = create_directory_link(source, target) {
                for link in created.iter().rev() {
                    let _ = remove_directory_link(link);
                }
                return Err(format!(
                    "无法在游戏 Mods 中创建目录联接“{}”：{error}",
                    target.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
            created.push(target.clone());
        }

        package.enabled = true;
        package.deployed_mods_dir = Some(mods_dir.to_string_lossy().into_owned());
        let mut new_store = self.store.clone();
        new_store.packages[index] = package;
        if let Err(error) = self.save_store(&new_store) {
            for link in created.iter().rev() {
                let _ = remove_directory_link(link);
            }
            return Err(format!("保存模组开关状态失败，已撤销本次部署：{error}"));
        }
        self.store = new_store;
        Ok(())
    }

    fn disable_package(&mut self, id: u64, game_dir: &Path) -> Result<(), String> {
        let index = self
            .store
            .packages
            .iter()
            .position(|package| package.id == id)
            .ok_or_else(|| "没有找到这个模组包。".to_owned())?;
        if !self.store.packages[index].enabled {
            return Err("这个模组的开关还没有打开。".to_owned());
        }
        let package = self.store.packages[index].clone();
        let mods_dir = package
            .deployed_mods_dir
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| game_dir.join("Mods"));
        let mut removals = Vec::new();
        for component in &package.components {
            let link_name = component
                .link_name
                .as_deref()
                .ok_or_else(|| format!("“{}”缺少部署记录。", component.name))?;
            let source = component_directory(&self.library_dir, &package, component);
            let target = mods_dir.join(link_name);
            match fs::symlink_metadata(&target) {
                Ok(_) => {
                    if !is_directory_link(&target) || !paths_same(&target, &source) {
                        return Err(format!(
                            "游戏 Mods 中的“{link_name}”不是 LMM 指向这个模组的目录联接，已取消关闭开关。"
                        ));
                    }
                    removals.push((target, source));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!("无法检查游戏目录中的“{link_name}”：{error}"));
                }
            }
        }

        let mut removed: Vec<(PathBuf, PathBuf)> = Vec::new();
        for (target, source) in &removals {
            if let Err(error) = remove_directory_link(target) {
                for link in removed.iter().rev() {
                    let _ = create_directory_link(&link.1, &link.0);
                }
                return Err(format!(
                    "无法解除“{}”的目录联接：{error}",
                    target.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
            removed.push((target.clone(), source.clone()));
        }

        let mut new_package = package;
        new_package.enabled = false;
        new_package.deployed_mods_dir = None;
        let mut new_store = self.store.clone();
        new_store.packages[index] = new_package;
        if let Err(error) = self.save_store(&new_store) {
            let mut rollback_failed = false;
            for (target, source) in &removals {
                if create_directory_link(source, target).is_err() {
                    rollback_failed = true;
                }
            }
            if rollback_failed {
                return Err(format!(
                    "保存模组开关状态失败，且部分目录联接未能恢复：{error}"
                ));
            }
            return Err(format!(
                "保存模组开关状态失败，已恢复本次解除的目录联接：{error}"
            ));
        }
        self.store = new_store;
        Ok(())
    }

    /// 按依赖顺序尝试启用所有关闭的模组，返回成功数量和最终仍失败的项。
    fn enable_all_packages(&mut self, game_dir: &Path) -> BulkToggleResult {
        let mut pending: Vec<(u64, String)> = self
            .store
            .packages
            .iter()
            .filter(|package| !package.enabled)
            .map(|package| (package.id, package.name.clone()))
            .collect();
        let mut changed = 0usize;
        let mut failures = Vec::new();
        while !pending.is_empty() {
            let mut next = Vec::new();
            let mut progressed = false;
            for (id, name) in pending {
                match self.enable_package(id, game_dir) {
                    Ok(()) => {
                        changed += 1;
                        progressed = true;
                    }
                    Err(error) => next.push((id, name, error)),
                }
            }
            if next.is_empty() {
                failures.clear();
                break;
            }
            if !progressed {
                failures = next
                    .into_iter()
                    .map(|(_, name, error)| (name, error))
                    .collect();
                break;
            }
            pending = next
                .into_iter()
                .map(|(id, name, _error)| (id, name))
                .collect();
        }
        BulkToggleResult { changed, failures }
    }

    /// 停用所有已开启的模组；单个失败不会阻止继续处理其他模组。
    fn disable_all_packages(&mut self, game_dir: &Path) -> BulkToggleResult {
        let enabled: Vec<(u64, String)> = self
            .store
            .packages
            .iter()
            .filter(|package| package.enabled)
            .map(|package| (package.id, package.name.clone()))
            .collect();
        let mut changed = 0usize;
        let mut failures = Vec::new();
        for (id, name) in enabled {
            match self.disable_package(id, game_dir) {
                Ok(()) => changed += 1,
                Err(error) => failures.push((name, error)),
            }
        }
        BulkToggleResult { changed, failures }
    }

    fn remove_package(&mut self, id: u64) -> Result<(), String> {
        let index = self
            .store
            .packages
            .iter()
            .position(|package| package.id == id)
            .ok_or_else(|| "没有找到这个模组包。".to_owned())?;
        if self.store.packages[index].enabled {
            return Err("请先关闭这个模组的开关，再从模组库移除。".to_owned());
        }
        let package = self.store.packages[index].clone();
        let library_path = self.library_dir.join(package.id.to_string());
        let trash_path =
            self.library_dir
                .join(format!(".lmm-trash-{}-{}", package.id, next_nonce()));
        let moved_to_trash = if library_path.exists() {
            fs::rename(&library_path, &trash_path)
                .map_err(|error| format!("无法从模组库移除文件：{error}"))?;
            true
        } else {
            false
        };
        let mut new_store = self.store.clone();
        new_store.packages.remove(index);
        if let Err(error) = self.save_store(&new_store) {
            if moved_to_trash {
                let _ = fs::rename(&trash_path, &library_path);
            }
            return Err(format!("保存模组库记录失败，已撤销移除：{error}"));
        }
        self.store = new_store;
        if moved_to_trash && let Err(error) = fs::remove_dir_all(&trash_path) {
            return Err(format!(
                "已从模组库移除“{}”，但临时目录 {} 未能清理：{error}",
                package.name,
                trash_path.display()
            ));
        }
        Ok(())
    }
}

fn build_import_package(
    archive_path: &Path,
    staging: &Path,
    id: u64,
    source_archive: &str,
) -> Result<ModPackage, String> {
    fs::create_dir_all(staging).map_err(|error| format!("无法创建导入临时目录：{error}"))?;
    extract_mod_archive(archive_path, staging)?;
    let discovered = discover_components(staging)?;
    if discovered.is_empty() {
        return Err("压缩包中没有找到 manifest.json，可能不是 SMAPI 模组包。".to_owned());
    }
    let mut archive_ids = HashSet::new();
    for component in &discovered {
        let normalized = component.manifest.unique_id.to_ascii_lowercase();
        if !archive_ids.insert(normalized) {
            return Err(format!(
                "压缩包中重复出现 UniqueID“{}”。",
                component.manifest.unique_id
            ));
        }
    }
    let primary_index = discovered
        .iter()
        .position(|component| !component.manifest.entry_dll.trim().is_empty())
        .unwrap_or(0);
    let components: Vec<ModComponent> = discovered
        .into_iter()
        .map(|component| {
            let nexus_mod_id = nexus_mod_id_from_update_keys(&component.manifest.update_keys);
            let required_dependencies = required_dependency_ids(&component.manifest);
            ModComponent {
                relative_dir: component.relative_dir,
                name: component.manifest.name,
                version: component.manifest.version,
                author: component.manifest.author,
                unique_id: component.manifest.unique_id,
                link_name: None,
                nexus_mod_id,
                required_dependencies,
            }
        })
        .collect();
    let first = &components[primary_index];
    Ok(ModPackage {
        id,
        name: first.name.clone(),
        version: first.version.clone(),
        author: first.author.clone(),
        source_archive: source_archive.to_owned(),
        previous_source_archives: Vec::new(),
        components,
        enabled: false,
        deployed_mods_dir: None,
    })
}

fn package_has_source_archive(package: &ModPackage, file_name: &str) -> bool {
    package.source_archive.eq_ignore_ascii_case(file_name)
        || package
            .previous_source_archives
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(file_name))
}

fn preserve_update_user_files(
    library_dir: &Path,
    old_package: &ModPackage,
    new_package_dir: &Path,
    new_package: &ModPackage,
) -> Result<(), String> {
    let old_package_dir = library_dir.join(old_package.id.to_string());
    for old_component in &old_package.components {
        let Some(new_component) = new_package.components.iter().find(|component| {
            component
                .unique_id
                .eq_ignore_ascii_case(&old_component.unique_id)
        }) else {
            continue;
        };
        let old_component_dir = component_path_in(&old_package_dir, old_component);
        if !old_component_dir.is_dir() {
            continue;
        }
        let new_component_dir = component_path_in(new_package_dir, new_component);
        copy_update_user_files(&old_component_dir, &new_component_dir, &PathBuf::new())?;
    }
    Ok(())
}

fn copy_update_user_files(old_root: &Path, new_root: &Path, relative: &Path) -> Result<(), String> {
    let directory = old_root.join(relative);
    let entries = fs::read_dir(&directory)
        .map_err(|error| format!("无法读取旧版本目录 {}：{error}", directory.display()))?;
    for entry in entries {
        let entry = entry
            .map_err(|error| format!("无法读取旧版本目录 {}：{error}", directory.display()))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("无法检查旧版本文件 {}：{error}", entry.path().display()))?;
        let name = entry.file_name();
        let child_relative = relative.join(&name);
        if file_type.is_dir() {
            copy_update_user_files(old_root, new_root, &child_relative)?;
        } else if file_type.is_file() && should_preserve_update_file(&child_relative) {
            let source = old_root.join(&child_relative);
            let target = new_root.join(&child_relative);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|error| {
                    format!("无法创建更新后的配置目录 {}：{error}", parent.display())
                })?;
            }
            fs::copy(&source, &target).map_err(|error| {
                format!("无法保留已有配置或中文译文 {}：{error}", source.display())
            })?;
        }
    }
    Ok(())
}

fn should_preserve_update_file(relative: &Path) -> bool {
    let parts: Vec<String> = relative
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    if parts
        .last()
        .is_some_and(|name| name.eq_ignore_ascii_case("config.json"))
    {
        return true;
    }
    for (index, part) in parts.iter().enumerate() {
        if !part.eq_ignore_ascii_case("i18n") {
            continue;
        }
        let Some(next) = parts.get(index + 1) else {
            continue;
        };
        if parts.len() == index + 2 && next.eq_ignore_ascii_case("zh.json") {
            return true;
        }
        if parts.len() > index + 2 && next.eq_ignore_ascii_case("zh") {
            return true;
        }
    }
    false
}

fn next_nonce() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    format!("{}-{nanos}", std::process::id())
}

struct BackupExportStats {
    package_count: usize,
    file_count: usize,
    bytes: u64,
    entry_count: usize,
}

struct BackupExportEntry {
    path: PathBuf,
    relative: PathBuf,
    is_dir: bool,
}

fn collect_backup_entries(
    root: &Path,
    relative: &Path,
    entries: &mut Vec<BackupExportEntry>,
) -> Result<(), String> {
    let directory = if relative.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(relative)
    };
    let entries_iter = fs::read_dir(&directory)
        .map_err(|error| format!("无法读取模组库目录 {}：{error}", directory.display()))?;
    let mut children = entries_iter
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("无法读取模组库目录 {}：{error}", directory.display()))?;
    children.sort_by(|left, right| {
        left.file_name()
            .to_string_lossy()
            .to_lowercase()
            .cmp(&right.file_name().to_string_lossy().to_lowercase())
            .then_with(|| left.file_name().cmp(&right.file_name()))
    });
    for entry in children {
        let file_type = entry
            .file_type()
            .map_err(|error| format!("无法检查模组库文件 {}：{error}", entry.path().display()))?;
        let child_relative = relative.join(entry.file_name());
        if file_type.is_dir() {
            entries.push(BackupExportEntry {
                path: entry.path(),
                relative: child_relative.clone(),
                is_dir: true,
            });
            collect_backup_entries(root, &child_relative, entries)?;
        } else if file_type.is_file() {
            entries.push(BackupExportEntry {
                path: entry.path(),
                relative: child_relative,
                is_dir: false,
            });
        } else {
            return Err(format!(
                "模组库目录 {} 中包含符号链接或特殊文件，无法备份。",
                entry.path().display()
            ));
        }
    }
    Ok(())
}

fn backup_archive_entry_name(base: &str, relative: &Path, is_dir: bool) -> String {
    let mut name = base.to_owned();
    for component in relative.components() {
        if let Component::Normal(part) = component {
            name.push('/');
            name.push_str(&part.to_string_lossy());
        }
    }
    if is_dir {
        name.push('/');
    }
    name
}

fn backup_package_from(package: &ModPackage) -> BackupPackage {
    BackupPackage {
        id: package.id,
        name: package.name.clone(),
        version: package.version.clone(),
        author: package.author.clone(),
        source_archive: package.source_archive.clone(),
        previous_source_archives: package.previous_source_archives.clone(),
        components: package.components.clone(),
    }
}

fn write_library_backup(
    library: &ModLibrary,
    destination: &Path,
    selected_ids: Option<&HashSet<u64>>,
) -> Result<BackupExportStats, String> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| format!("无法创建备份压缩包：{error}"))?;
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut stats = BackupExportStats {
        package_count: 0,
        file_count: 0,
        bytes: 0,
        entry_count: 1,
    };
    if stats.entry_count > MAX_BACKUP_ENTRIES {
        return Err("导出内容超过模组库备份大小限制。".to_owned());
    }
    let mut packages: Vec<&ModPackage> = library
        .store
        .packages
        .iter()
        .filter(|package| selected_ids.is_none_or(|ids| ids.contains(&package.id)))
        .collect();
    packages.sort_by_key(|package| package.id);
    if packages.is_empty() {
        return Err("没有选择要导出的模组。".to_owned());
    }
    let manifest = BackupManifest {
        format: BACKUP_FORMAT.to_owned(),
        version: BACKUP_VERSION,
        exported_at_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs()),
        packages: packages
            .iter()
            .map(|package| backup_package_from(package))
            .collect(),
    };
    let manifest_data = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| format!("无法生成备份元数据：{error}"))?;
    writer
        .start_file(BACKUP_MANIFEST_FILE, options)
        .map_err(|error| format!("无法写入备份元数据：{error}"))?;
    writer
        .write_all(&manifest_data)
        .map_err(|error| format!("无法写入备份元数据：{error}"))?;
    writer
        .write_all(b"\n")
        .map_err(|error| format!("无法写入备份元数据：{error}"))?;

    for package in packages {
        let package_dir = library.library_dir.join(package.id.to_string());
        if !package_dir.is_dir() {
            return Err(format!(
                "模组库中缺少“{}”的目录：{}",
                package.name,
                package_dir.display()
            ));
        }
        let root_name = format!("Mods/{}", package.id);
        stats.entry_count += 1;
        if stats.entry_count > MAX_BACKUP_ENTRIES {
            return Err("导出内容超过模组库备份大小限制。".to_owned());
        }
        writer
            .add_directory(format!("{root_name}/"), options)
            .map_err(|error| format!("无法写入备份目录（{}）：{error}", package.name))?;

        let mut entries = Vec::new();
        collect_backup_entries(&package_dir, Path::new(""), &mut entries)?;
        for entry in entries {
            stats.entry_count += 1;
            if stats.entry_count > MAX_BACKUP_ENTRIES {
                return Err("导出内容超过模组库备份大小限制。".to_owned());
            }
            let archive_name = backup_archive_entry_name(&root_name, &entry.relative, entry.is_dir);
            if entry.is_dir {
                writer
                    .add_directory(archive_name, options)
                    .map_err(|error| format!("无法写入备份目录：{error}"))?;
                continue;
            }
            let file = File::open(&entry.path)
                .map_err(|error| format!("无法读取 {}：{error}", entry.path.display()))?;
            writer.start_file(archive_name, options).map_err(|error| {
                format!("无法写入备份文件（{}）：{error}", entry.path.display())
            })?;
            let written = io::copy(&mut &file, &mut writer).map_err(|error| {
                format!("写入备份文件失败（{}）：{error}", entry.path.display())
            })?;
            stats.file_count += 1;
            stats.bytes = stats.bytes.saturating_add(written);
            if stats.bytes > MAX_BACKUP_BYTES {
                return Err(format!(
                    "模组库超过 {} 的备份大小上限。",
                    format_bytes(MAX_BACKUP_BYTES)
                ));
            }
        }
        stats.package_count += 1;
    }
    let file = writer
        .finish()
        .map_err(|error| format!("无法完成备份压缩包：{error}"))?;
    file.sync_all()
        .map_err(|error| format!("无法保存备份压缩包：{error}"))?;
    Ok(stats)
}

#[cfg(test)]
pub(crate) fn export_library_backup(
    manager_root: &Path,
    destination: &Path,
) -> Result<BackupExportReport, String> {
    export_library_backup_filtered(manager_root, destination, None)
}

pub(crate) fn export_library_backup_selected(
    manager_root: &Path,
    destination: &Path,
    selected_ids: &HashSet<u64>,
) -> Result<BackupExportReport, String> {
    export_library_backup_filtered(manager_root, destination, Some(selected_ids))
}

fn export_library_backup_filtered(
    manager_root: &Path,
    destination: &Path,
    selected_ids: Option<&HashSet<u64>>,
) -> Result<BackupExportReport, String> {
    let library = ModLibrary::load(manager_root)?;
    if library.store.packages.is_empty() {
        return Err("模组库为空，没有可导出的模组。".to_owned());
    }
    if destination.exists() {
        return Err(format!("备份文件已经存在：{}", destination.display()));
    }
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|error| format!("无法创建备份目录：{error}"))?;
    let file_name = destination
        .file_name()
        .ok_or_else(|| "备份文件名无效。".to_owned())?
        .to_string_lossy()
        .into_owned();
    let temporary = parent.join(format!(".{file_name}.tmp-{}", next_nonce()));
    let stats = match write_library_backup(&library, &temporary, selected_ids) {
        Ok(stats) => stats,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
    };
    if let Err(error) = fs::rename(&temporary, destination) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("无法完成备份压缩包：{error}"));
    }
    Ok(BackupExportReport {
        package_count: stats.package_count,
        file_count: stats.file_count,
        bytes: stats.bytes,
        path: destination.to_path_buf(),
    })
}

fn sanitize_backup_relative_dir(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Some(PathBuf::new());
    }
    let normalized = raw.replace('\\', "/");
    let mut result = PathBuf::new();
    for component in Path::new(&normalized).components() {
        match component {
            Component::Normal(part) => {
                let text = part.to_string_lossy();
                if text.contains(':') || text.contains('\0') {
                    return None;
                }
                result.push(part);
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(result)
}

fn rollback_moved_backup_packages(moved: &[(PathBuf, PathBuf)]) {
    for (source, destination) in moved.iter().rev() {
        let _ = fs::rename(destination, source);
    }
}

fn validate_backup_packages(
    staging: &Path,
    manifest: &BackupManifest,
    archive_name: &str,
) -> Result<Vec<BackupPackage>, String> {
    if manifest.format != BACKUP_FORMAT {
        return Err("不是 LMM 模组库备份压缩包：格式标识不匹配。".to_owned());
    }
    if manifest.version != BACKUP_VERSION {
        return Err(format!(
            "不支持的 LMM 模组库备份版本：{}。",
            manifest.version
        ));
    }
    if manifest.packages.is_empty() {
        return Err("备份压缩包中没有模组包。".to_owned());
    }
    let mut original_ids = HashSet::new();
    let mut validated = Vec::new();
    for package in &manifest.packages {
        if package.id == 0 || !original_ids.insert(package.id) {
            return Err(format!("备份中的模组编号无效或重复：{}。", package.id));
        }
        let package_dir = staging.join("Mods").join(package.id.to_string());
        if !package_dir.is_dir() {
            return Err(format!("备份压缩包中缺少模组目录：Mods/{}。", package.id));
        }
        if package.components.is_empty() {
            return Err(format!(
                "备份中的模组“{}”没有任何组件记录。",
                package.name.trim()
            ));
        }
        let mut component_ids = HashSet::new();
        let mut components = Vec::new();
        for component in &package.components {
            let name = component.name.trim();
            let unique_id = component.unique_id.trim();
            if name.is_empty() || unique_id.is_empty() {
                return Err(format!(
                    "备份中的模组“{}”包含无效的组件记录。",
                    package.name.trim()
                ));
            }
            let normalized_id = unique_id.to_ascii_lowercase();
            if !component_ids.insert(normalized_id) {
                return Err(format!(
                    "备份中的模组“{}”包含重复的 UniqueID：{}。",
                    package.name.trim(),
                    unique_id
                ));
            }
            let relative =
                sanitize_backup_relative_dir(&component.relative_dir).ok_or_else(|| {
                    format!(
                        "备份中的模组“{}”包含不安全的组件目录：{}。",
                        package.name.trim(),
                        component.relative_dir
                    )
                })?;
            let component_dir = if relative.as_os_str().is_empty() {
                package_dir.clone()
            } else {
                package_dir.join(&relative)
            };
            if !component_dir.is_dir() {
                return Err(format!(
                    "备份中的模组“{}”缺少组件目录：{}。",
                    package.name.trim(),
                    component.relative_dir
                ));
            }
            let mut component = component.clone();
            component.relative_dir = relative.to_string_lossy().replace('\\', "/");
            component.name = name.to_owned();
            component.version = component.version.trim().to_owned();
            component.author = component.author.trim().to_owned();
            component.unique_id = unique_id.to_owned();
            component.link_name = None;
            component.required_dependencies = component
                .required_dependencies
                .iter()
                .map(|dependency| dependency.trim())
                .filter(|dependency| !dependency.is_empty())
                .map(str::to_owned)
                .collect();
            components.push(component);
        }
        let first = &components[0];
        let name = {
            let trimmed = package.name.trim();
            if trimmed.is_empty() {
                first.name.clone()
            } else {
                trimmed.to_owned()
            }
        };
        let source_archive = {
            let trimmed = package.source_archive.trim();
            if trimmed.is_empty() {
                format!("{archive_name}#{}", package.id)
            } else {
                trimmed.to_owned()
            }
        };
        validated.push(BackupPackage {
            id: package.id,
            name,
            version: if package.version.trim().is_empty() {
                first.version.clone()
            } else {
                package.version.trim().to_owned()
            },
            author: if package.author.trim().is_empty() {
                first.author.clone()
            } else {
                package.author.trim().to_owned()
            },
            source_archive,
            previous_source_archives: package.previous_source_archives.clone(),
            components,
        });
    }
    Ok(validated)
}

pub(crate) fn import_library_backup(
    manager_root: &Path,
    archive_path: &Path,
) -> Result<BackupImportReport, String> {
    let archive_path =
        fs::canonicalize(archive_path).map_err(|error| format!("无法找到备份压缩包：{error}"))?;
    if !archive_path.is_file() {
        return Err("备份压缩包不是文件。".to_owned());
    }
    let archive_name = archive_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("backup.zip")
        .to_owned();
    fs::create_dir_all(manager_root).map_err(|error| format!("无法创建模组库目录：{error}"))?;
    let staging = manager_root.join(format!(".backup-import-{}", next_nonce()));
    let result = (|| -> Result<BackupImportReport, String> {
        fs::create_dir_all(&staging).map_err(|error| format!("无法创建备份临时目录：{error}"))?;
        extract_backup_archive(&archive_path, &staging)?;
        let manifest_path = staging.join(BACKUP_MANIFEST_FILE);
        let manifest_text = fs::read_to_string(&manifest_path)
            .map_err(|_| "不是 LMM 模组库备份压缩包：缺少 lmm-library-backup.json。".to_owned())?;
        let manifest: BackupManifest = serde_json::from_str(&manifest_text)
            .map_err(|error| format!("无法解析备份元数据：{error}"))?;
        let packages = validate_backup_packages(&staging, &manifest, &archive_name)?;
        let mut library = ModLibrary::load(manager_root)?;
        let mut existing_ids: HashSet<String> = library
            .store
            .packages
            .iter()
            .flat_map(|package| package.components.iter())
            .map(|component| component.unique_id.to_ascii_lowercase())
            .collect();
        let mut accepted = Vec::new();
        let mut conflicts = Vec::new();
        for package in packages {
            let conflicting_ids: Vec<String> = package
                .components
                .iter()
                .filter(|component| {
                    existing_ids.contains(&component.unique_id.to_ascii_lowercase())
                })
                .map(|component| component.unique_id.clone())
                .collect();
            if !conflicting_ids.is_empty() {
                conflicts.push(BackupConflict {
                    name: package.name.clone(),
                    reason: format!("UniqueID 已存在：{}", conflicting_ids.join("、")),
                });
                continue;
            }
            for component in &package.components {
                existing_ids.insert(component.unique_id.to_ascii_lowercase());
            }
            accepted.push(package);
        }
        let total = manifest.packages.len();
        let skipped = conflicts.len();
        if accepted.is_empty() {
            return Ok(BackupImportReport {
                total,
                imported: 0,
                skipped,
                conflicts,
            });
        }

        fs::create_dir_all(&library.library_dir)
            .map_err(|error| format!("无法创建模组库目录：{error}"))?;
        let mut next_id = library.store.next_id.max(1);
        let mut moved = Vec::new();
        let mut restored = Vec::new();
        for package in accepted {
            while library.library_dir.join(next_id.to_string()).exists()
                || library
                    .store
                    .packages
                    .iter()
                    .any(|existing| existing.id == next_id)
            {
                next_id = next_id.saturating_add(1);
            }
            let new_id = next_id;
            let source_dir = staging.join("Mods").join(package.id.to_string());
            let final_dir = library.library_dir.join(new_id.to_string());
            if final_dir.exists() {
                rollback_moved_backup_packages(&moved);
                return Err(format!(
                    "模组库目录 {} 已存在，已取消导入。",
                    final_dir.display()
                ));
            }
            if let Err(error) = fs::rename(&source_dir, &final_dir) {
                rollback_moved_backup_packages(&moved);
                return Err(format!(
                    "无法把备份中的模组“{}”移入模组库：{error}",
                    package.name
                ));
            }
            moved.push((source_dir, final_dir));
            restored.push(ModPackage {
                id: new_id,
                name: package.name,
                version: package.version,
                author: package.author,
                source_archive: package.source_archive,
                previous_source_archives: package.previous_source_archives,
                components: package.components,
                enabled: false,
                deployed_mods_dir: None,
            });
            next_id = next_id.saturating_add(1);
        }
        let mut new_store = library.store.clone();
        new_store.packages.extend(restored.iter().cloned());
        new_store.next_id = next_id;
        if let Err(error) = library.save_store(&new_store) {
            rollback_moved_backup_packages(&moved);
            return Err(format!("保存模组库记录失败，已取消本次导入：{error}"));
        }
        library.store = new_store;
        Ok(BackupImportReport {
            total,
            imported: restored.len(),
            skipped,
            conflicts,
        })
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

fn extract_mod_archive(archive_path: &Path, destination: &Path) -> Result<(), String> {
    extract_archive_limited(
        archive_path,
        destination,
        MAX_ARCHIVE_ENTRIES,
        MAX_EXTRACTED_BYTES,
        "模组包",
    )
}

fn extract_backup_archive(archive_path: &Path, destination: &Path) -> Result<(), String> {
    extract_archive_limited(
        archive_path,
        destination,
        MAX_BACKUP_ENTRIES,
        MAX_BACKUP_BYTES,
        "备份压缩包",
    )
}

fn extract_archive_limited(
    archive_path: &Path,
    destination: &Path,
    max_entries: usize,
    max_bytes: u64,
    label: &str,
) -> Result<(), String> {
    let file = File::open(archive_path).map_err(|error| format!("无法读取{label}：{error}"))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|error| format!("{label}不是有效的 zip 文件：{error}"))?;
    if archive.len() > max_entries {
        return Err(format!(
            "{label}包含过多文件（{} 个），已取消导入。",
            archive.len()
        ));
    }
    let mut extracted_bytes = 0u64;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("读取{label}内容失败：{error}"))?;
        let Some(relative_path) = entry.enclosed_name() else {
            return Err(format!("{label}中包含不安全的路径，已取消导入。"));
        };
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(format!("{label}中包含符号链接，已拒绝导入。"));
        }
        let output_path = destination.join(relative_path);
        if entry.is_dir() {
            fs::create_dir_all(&output_path)
                .map_err(|error| format!("无法创建解压子目录：{error}"))?;
            continue;
        }
        if entry.size() > max_bytes.saturating_sub(extracted_bytes) {
            return Err(format!(
                "{label}解压后超过 {} 上限，已取消导入。",
                format_bytes(max_bytes)
            ));
        }
        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("无法创建解压子目录：{error}"))?;
        }
        let mut output =
            File::create(&output_path).map_err(|error| format!("无法写入解压文件：{error}"))?;
        let remaining = max_bytes.saturating_sub(extracted_bytes);
        let mut limited = (&mut entry).take(remaining.saturating_add(1));
        let written = io::copy(&mut limited, &mut output)
            .map_err(|error| format!("解压{label}失败：{error}"))?;
        if written > remaining {
            return Err(format!(
                "{label}解压后超过 {} 上限，已取消导入。",
                format_bytes(max_bytes)
            ));
        }
        extracted_bytes = extracted_bytes.saturating_add(written);
    }
    Ok(())
}

fn discover_components(root: &Path) -> Result<Vec<DiscoveredComponent>, String> {
    let mut components = Vec::new();
    discover_components_in(root, root, &mut components)?;
    Ok(components)
}

fn discover_components_in(
    root: &Path,
    directory: &Path,
    components: &mut Vec<DiscoveredComponent>,
) -> Result<(), String> {
    if let Some(manifest_path) = find_manifest_file(directory)? {
        let manifest = read_smapi_manifest(&manifest_path)?;
        if manifest.name.trim().is_empty() {
            return Err(format!("{} 缺少模组名称。", manifest_path.display()));
        }
        if manifest.unique_id.trim().is_empty() {
            return Err(format!("{} 缺少 UniqueID。", manifest_path.display()));
        }
        let relative = directory
            .strip_prefix(root)
            .map_err(|_| "无法计算模组在压缩包中的相对路径。".to_owned())?
            .to_string_lossy()
            .replace('\\', "/");
        components.push(DiscoveredComponent {
            relative_dir: relative,
            manifest: SmapiManifest {
                name: manifest.name.trim().to_owned(),
                author: manifest.author.trim().to_owned(),
                version: manifest.version.trim().to_owned(),
                unique_id: manifest.unique_id.trim().to_owned(),
                update_keys: manifest.update_keys,
                entry_dll: manifest.entry_dll.trim().to_owned(),
                dependencies: manifest.dependencies,
                content_pack_for: manifest.content_pack_for,
            },
        });
        return Ok(());
    }
    let mut directories = Vec::new();
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("无法读取解压目录 {}：{error}", directory.display()))?;
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|file_type| file_type.is_dir()) {
            directories.push(entry.path());
        }
    }
    directories.sort_by(|left, right| {
        left.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
            .cmp(
                &right
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase(),
            )
    });
    for child in directories {
        discover_components_in(root, &child, components)?;
    }
    Ok(())
}

fn find_manifest_file(directory: &Path) -> Result<Option<PathBuf>, String> {
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("无法读取 {}：{error}", directory.display()))?;
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|file_type| file_type.is_file())
            && entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(MANIFEST_FILE)
        {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

fn read_smapi_manifest(path: &Path) -> Result<SmapiManifest, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("无法读取 {}：{error}", path.display()))?;
    serde_json::from_str(&strip_jsonc(&text))
        .map_err(|error| format!("无法解析 {}：{error}", path.display()))
}

/// SMAPI 允许在 manifest.json 中使用注释，而 serde_json 只接受严格 JSON。
pub(crate) fn strip_jsonc(text: &str) -> String {
    let without_comments = strip_json_comments(text);
    remove_trailing_commas(&without_comments)
}

fn strip_json_comments(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut in_string = false;
    while let Some(character) = chars.next() {
        if in_string {
            output.push(character);
            match character {
                '\\' => {
                    if let Some(escaped) = chars.next() {
                        output.push(escaped);
                    }
                }
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        if character == '"' {
            in_string = true;
            output.push(character);
            continue;
        }
        if character == '/' {
            match chars.peek() {
                Some('/') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if next == '\n' {
                            output.push('\n');
                            break;
                        }
                    }
                }
                Some('*') => {
                    chars.next();
                    let mut previous = '\0';
                    for next in chars.by_ref() {
                        if previous == '*' && next == '/' {
                            break;
                        }
                        previous = next;
                    }
                }
                _ => output.push(character),
            }
        } else {
            output.push(character);
        }
    }
    output
}

fn remove_trailing_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut output = String::with_capacity(text.len());
    let mut in_string = false;
    let mut index = 0;
    while index < chars.len() {
        let character = chars[index];
        if in_string {
            output.push(character);
            if character == '\\' && index + 1 < chars.len() {
                index += 1;
                output.push(chars[index]);
            } else if character == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if character == '"' {
            in_string = true;
            output.push(character);
            index += 1;
            continue;
        }
        if character == ',' {
            let mut lookahead = index + 1;
            while lookahead < chars.len() && chars[lookahead].is_whitespace() {
                lookahead += 1;
            }
            if lookahead < chars.len() && matches!(chars[lookahead], '}' | ']') {
                index += 1;
                continue;
            }
        }
        output.push(character);
        index += 1;
    }
    output
}

fn component_directory(
    library_dir: &Path,
    package: &ModPackage,
    component: &ModComponent,
) -> PathBuf {
    let package_dir = library_dir.join(package.id.to_string());
    component_path_in(&package_dir, component)
}

fn component_path_in(package_dir: &Path, component: &ModComponent) -> PathBuf {
    if component.relative_dir.is_empty() {
        package_dir.to_path_buf()
    } else {
        package_dir.join(&component.relative_dir)
    }
}

fn default_link_name(package_id: u64, package_name: &str, component: &ModComponent) -> String {
    let base = if component.relative_dir.is_empty() {
        package_name.to_owned()
    } else {
        component
            .relative_dir
            .rsplit('/')
            .next()
            .unwrap_or(&component.name)
            .to_owned()
    };
    sanitize_link_name(&base).unwrap_or_else(|| format!("mod-{package_id}-{}", component.unique_id))
}

fn sanitize_link_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|character| {
            !character.is_control()
                && !matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
        })
        .take(100)
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']).to_owned();
    (!cleaned.is_empty() && cleaned != "." && cleaned != "..").then_some(cleaned)
}

fn validate_link_name(name: &str) -> Result<(), String> {
    if sanitize_link_name(name).as_deref() != Some(name) {
        return Err(format!("模组库记录中的部署目录名“{name}”无效。"));
    }
    Ok(())
}

fn unique_link_name(base: &str, used: &HashSet<String>) -> String {
    let base = sanitize_link_name(base).unwrap_or_else(|| "mod".to_owned());
    for index in 1..=9999 {
        let candidate = if index == 1 {
            base.clone()
        } else {
            format!("{base} ({index})")
        };
        if !used.contains(&candidate.to_ascii_lowercase()) {
            return candidate;
        }
    }
    let fallback = format!("{base}-{}", next_nonce());
    fallback
}

fn paths_same(left: &Path, right: &Path) -> bool {
    let left = fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let right = fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    let left = left.to_string_lossy();
    let right = right.to_string_lossy();
    if cfg!(windows) {
        left.eq_ignore_ascii_case(&right)
    } else {
        left == right
    }
}

#[cfg(windows)]
fn is_directory_link(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    fs::symlink_metadata(path).is_ok_and(|metadata| {
        metadata.file_type().is_symlink()
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    })
}

#[cfg(not(windows))]
fn is_directory_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink())
}

#[cfg(windows)]
fn create_directory_link(target: &Path, link: &Path) -> Result<(), String> {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        },
        System::{
            IO::DeviceIoControl, Ioctl::FSCTL_SET_REPARSE_POINT,
            SystemServices::IO_REPARSE_TAG_MOUNT_POINT,
        },
    };

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    let target =
        fs::canonicalize(target).map_err(|error| format!("无法定位模组库目录：{error}"))?;
    let plain_target = target.to_string_lossy();
    let plain_target = plain_target.strip_prefix(r"\\?\").unwrap_or(&plain_target);
    let substitute = if let Some(rest) = target.to_string_lossy().strip_prefix(r"\\?\UNC\") {
        format!(r"\??\UNC\{rest}")
    } else {
        format!(r"\??\{plain_target}")
    };
    let substitute_wide: Vec<u16> = substitute.encode_utf16().collect();
    let print_wide: Vec<u16> = plain_target.encode_utf16().collect();
    let substitute_bytes = substitute_wide
        .len()
        .checked_mul(2)
        .ok_or_else(|| "目录联接路径过长。".to_owned())?;
    let print_bytes = print_wide
        .len()
        .checked_mul(2)
        .ok_or_else(|| "目录联接路径过长。".to_owned())?;
    let path_buffer_bytes = (substitute_wide.len() + 1 + print_wide.len() + 1) * 2;
    let data_length = 8 + path_buffer_bytes;
    let total_length = 8 + data_length;
    if substitute_bytes > u16::MAX as usize || data_length > u16::MAX as usize {
        return Err("目录联接路径过长。".to_owned());
    }
    let mut buffer = vec![0u8; total_length];
    buffer[0..4].copy_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buffer[4..6].copy_from_slice(&(data_length as u16).to_le_bytes());
    buffer[8..10].copy_from_slice(&0u16.to_le_bytes());
    buffer[10..12].copy_from_slice(&(substitute_bytes as u16).to_le_bytes());
    buffer[12..14].copy_from_slice(&((substitute_bytes + 2) as u16).to_le_bytes());
    buffer[14..16].copy_from_slice(&(print_bytes as u16).to_le_bytes());
    let mut offset = 16;
    for unit in substitute_wide
        .iter()
        .chain(std::iter::once(&0u16))
        .chain(print_wide.iter())
        .chain(std::iter::once(&0u16))
    {
        buffer[offset..offset + 2].copy_from_slice(&unit.to_le_bytes());
        offset += 2;
    }

    fs::create_dir(link).map_err(|error| format!("无法创建空的联接目录：{error}"))?;
    let link_wide = wide(link);
    // SAFETY: the path is NUL-terminated and the handle is checked before use.
    let handle: HANDLE = unsafe {
        CreateFileW(
            link_wide.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null_mut(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = io::Error::last_os_error();
        let _ = fs::remove_dir(link);
        return Err(format!("无法打开新建的目录联接：{error}"));
    }
    let mut returned = 0u32;
    // SAFETY: `buffer` is valid for its full length while DeviceIoControl copies it.
    let result = unsafe {
        DeviceIoControl(
            handle,
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr().cast::<c_void>(),
            buffer.len() as u32,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
        )
    };
    // SAFETY: the handle was created above and is no longer needed.
    unsafe { CloseHandle(handle) };
    if result == 0 {
        let error = io::Error::last_os_error();
        let _ = fs::remove_dir(link);
        return Err(format!("写入目录联接失败：{error}"));
    }
    Ok(())
}

#[cfg(unix)]
fn create_directory_link(target: &Path, link: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, link).map_err(|error| format!("无法创建符号链接：{error}"))
}

#[cfg(not(any(windows, unix)))]
fn create_directory_link(_target: &Path, _link: &Path) -> Result<(), String> {
    Err("当前系统不支持创建目录联接。".to_owned())
}

#[cfg(windows)]
fn remove_directory_link(link: &Path) -> Result<(), String> {
    fs::remove_dir(link).map_err(|error| format!("{error}"))
}

#[cfg(unix)]
fn remove_directory_link(link: &Path) -> Result<(), String> {
    fs::remove_file(link).map_err(|error| format!("{error}"))
}

#[cfg(not(any(windows, unix)))]
fn remove_directory_link(_link: &Path) -> Result<(), String> {
    Err("当前系统不支持移除目录联接。".to_owned())
}

#[cfg(windows)]
fn game_process_running() -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
    };

    let targets = ["stardew valley.exe", "stardewmoddingapi.exe"];
    // SAFETY: passing zero for the process id takes a snapshot of all processes.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return false;
    }
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: `entry` is initialized with the required size.
    let mut found = unsafe { Process32FirstW(snapshot, &mut entry) != 0 };
    while found {
        let end = entry
            .szExeFile
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase();
        if targets.contains(&name.as_str()) {
            // SAFETY: the snapshot handle is valid and closed exactly once.
            unsafe { CloseHandle(snapshot) };
            return true;
        }
        // SAFETY: `entry` remains a valid PROCESSENTRY32W with the same layout.
        found = unsafe { Process32NextW(snapshot, &mut entry) != 0 };
    }
    // SAFETY: the snapshot handle is valid and closed exactly once.
    unsafe { CloseHandle(snapshot) };
    false
}

#[cfg(not(windows))]
fn game_process_running() -> bool {
    false
}

fn collect_i18n_directories(root: &Path, directories: &mut Vec<PathBuf>) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        let mut children = Vec::new();
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_dir() {
                continue;
            }
            let path = entry.path();
            if entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case("i18n")
            {
                directories.push(path);
            } else {
                children.push(path);
            }
        }
        children.sort();
        stack.extend(children.into_iter().rev());
    }
}

pub(crate) fn open_in_file_manager(folder: &Path) -> Result<(), String> {
    #[cfg(windows)]
    let mut command = Command::new("explorer.exe");
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    #[cfg(not(any(unix, windows)))]
    return Err("当前系统不支持自动打开文件夹，请手动打开模组库目录。".to_owned());
    #[cfg(any(unix, windows))]
    {
        command
            .arg(folder)
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("无法打开模组文件夹 {}：{error}", folder.display()))
    }
}

enum ModCoverEntry {
    Loading(Receiver<Result<ColorImage, String>>),
    Ready(TextureHandle),
    Failed,
}

#[derive(Default)]
struct ModCoverCache {
    entries: HashMap<u64, ModCoverEntry>,
    order: VecDeque<u64>,
    key_fingerprint: u64,
    has_key: bool,
}

impl ModCoverCache {
    fn set_key(&mut self, key: Option<&str>) {
        let has_key = key.is_some();
        let fingerprint = key.map_or(0, |value| {
            let mut hasher = DefaultHasher::new();
            value.hash(&mut hasher);
            hasher.finish()
        });
        if has_key != self.has_key || fingerprint != self.key_fingerprint {
            self.entries.clear();
            self.order.clear();
            self.key_fingerprint = fingerprint;
            self.has_key = has_key;
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let mut pending = false;
        for (mod_id, entry) in &mut self.entries {
            let ModCoverEntry::Loading(receiver) = entry else {
                continue;
            };
            match receiver.try_recv() {
                Ok(Ok(image)) => {
                    let name = format!("lmm-mod-cover:{mod_id}");
                    *entry =
                        ModCoverEntry::Ready(ctx.load_texture(name, image, TextureOptions::LINEAR));
                }
                Ok(Err(_)) => *entry = ModCoverEntry::Failed,
                Err(TryRecvError::Empty) => pending = true,
                Err(TryRecvError::Disconnected) => *entry = ModCoverEntry::Failed,
            }
        }
        if pending {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    fn prefetch(&mut self, ctx: &egui::Context, mod_ids: &[u64], key: Option<&str>) {
        let Some(key) = key else {
            return;
        };
        let mut active = self
            .entries
            .values()
            .filter(|entry| matches!(entry, ModCoverEntry::Loading(_)))
            .count();
        let mut spawned = false;
        for mod_id in mod_ids {
            if active >= MOD_COVER_MAX_ACTIVE {
                break;
            }
            if self.entries.contains_key(mod_id) {
                continue;
            }
            if self.entries.len() >= MOD_COVER_CACHE_CAPACITY {
                self.evict_one();
            }
            let key_for_thread = key.to_owned();
            let mod_id_for_thread = *mod_id;
            let (sender, receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = sender.send(fetch_nexus_mod_cover(mod_id_for_thread, &key_for_thread));
            });
            self.entries
                .insert(*mod_id, ModCoverEntry::Loading(receiver));
            self.order.push_back(*mod_id);
            active += 1;
            spawned = true;
        }
        if spawned {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    fn state(&self, mod_id: Option<u64>, key_available: bool) -> CoverState<'_> {
        if !key_available {
            return CoverState::Unavailable;
        }
        let Some(mod_id) = mod_id else {
            return CoverState::Unavailable;
        };
        match self.entries.get(&mod_id) {
            Some(ModCoverEntry::Ready(texture)) => CoverState::Ready(texture),
            Some(ModCoverEntry::Loading(_)) | None => CoverState::Loading,
            Some(ModCoverEntry::Failed) => CoverState::Unavailable,
        }
    }

    fn evict_one(&mut self) {
        while let Some(oldest) = self.order.pop_front() {
            if self.entries.remove(&oldest).is_some() {
                break;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ModUpdateCandidate {
    package_id: u64,
    package_name: String,
    installed_version: String,
    nexus_mod_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ModUpdateEntry {
    package_id: u64,
    package_name: String,
    installed_version: String,
    nexus_version: Option<String>,
    nexus_mod_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct ModUpdateReport {
    checked: usize,
    updates: Vec<ModUpdateEntry>,
    up_to_date: usize,
    local_newer: usize,
    unknown: Vec<ModUpdateEntry>,
    failed: usize,
    without_nexus: usize,
    errors: Vec<String>,
}

struct ModUpdateJob {
    receiver: Receiver<ModUpdateReport>,
    candidate_count: usize,
}

#[derive(Default)]
pub struct ModManager {
    root: Option<PathBuf>,
    loaded: bool,
    library: Option<ModLibrary>,
    load_error: Option<String>,
    candidate_error: Option<String>,
    candidates: Vec<PendingArchive>,
    notice: Option<(String, Color32)>,
    pending_notice: Option<(String, Color32)>,
    covers: ModCoverCache,
    mod_query: String,
    update_job: Option<ModUpdateJob>,
    update_report: Option<ModUpdateReport>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ModAction {
    None,
    Import(PathBuf),
    ImportAll,
    ImportLocal,
    Enable(u64),
    Disable(u64),
    EnableAll,
    DisableAll,
    CheckUpdates,
    Remove(u64),
    OpenFolder(u64),
    OpenLibrary,
    OpenGameMods,
}

impl ModManager {
    #[cfg(test)]
    pub fn from_root(root: PathBuf) -> Self {
        Self {
            root: Some(root),
            ..Self::default()
        }
    }

    fn ensure_loaded(&mut self) {
        self.ensure_loaded_with(config::ensure_manager_dir);
    }

    fn ensure_loaded_with(&mut self, resolve_default: impl FnOnce() -> Result<PathBuf, String>) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let root = match &self.root {
            Some(root) => root.clone(),
            None => match resolve_default() {
                Ok(root) => {
                    self.root = Some(root.clone());
                    root
                }
                Err(error) => {
                    self.load_error = Some(error);
                    return;
                }
            },
        };
        match ModLibrary::load(&root) {
            Ok(library) => self.library = Some(library),
            Err(error) => self.load_error = Some(error),
        }
    }

    pub(crate) fn manager_root(&mut self) -> Result<PathBuf, String> {
        self.ensure_loaded();
        if let Some(error) = &self.load_error {
            return Err(error.clone());
        }
        self.root
            .clone()
            .ok_or_else(|| "无法定位 LMManager 目录。".to_owned())
    }

    #[cfg(test)]
    pub(crate) fn package_count(&mut self) -> Result<usize, String> {
        self.ensure_loaded();
        if let Some(error) = &self.load_error {
            return Err(error.clone());
        }
        Ok(self
            .library
            .as_ref()
            .map_or(0, |library| library.store.packages.len()))
    }

    pub(crate) fn backup_package_options(&mut self) -> Result<Vec<BackupPackageOption>, String> {
        self.ensure_loaded();
        if let Some(error) = &self.load_error {
            return Err(error.clone());
        }
        let Some(library) = self.library.as_ref() else {
            return Err("模组库尚未加载。".to_owned());
        };
        let mut options: Vec<BackupPackageOption> = library
            .store
            .packages
            .iter()
            .map(|package| BackupPackageOption {
                id: package.id,
                name: package.name.clone(),
                version: package.version.clone(),
                author: package.author.clone(),
            })
            .collect();
        options.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(options)
    }

    /// 备份导入可能绕过当前实例直接更新 mods.json，完成后重新读取模组库。
    pub(crate) fn reload_library(&mut self) {
        self.clear_update_check();
        self.loaded = false;
        self.library = None;
        self.load_error = None;
        self.candidate_error = None;
        self.candidates.clear();
        self.notice = None;
        self.ensure_loaded();
    }

    /// 丢弃正在显示的更新结果；库内容变化后旧结果不再可信。
    fn clear_update_check(&mut self) {
        self.update_job = None;
        self.update_report = None;
    }

    fn poll_update_check(&mut self, ctx: &egui::Context) {
        let received = self.update_job.as_ref().map(|job| job.receiver.try_recv());
        match received {
            None => {}
            Some(Ok(report)) => {
                self.update_report = Some(report);
                self.update_job = None;
                ctx.request_repaint();
            }
            Some(Err(TryRecvError::Empty)) => {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.update_job = None;
                self.notice = Some(("更新检查意外中断，请重试。".to_owned(), theme::DANGER));
            }
        }
    }

    fn start_update_check(&mut self, key: Option<&str>) {
        if self.update_job.is_some() {
            return;
        }
        self.ensure_loaded();
        if let Some(error) = &self.load_error {
            let error = error.clone();
            self.notice = Some((format!("无法读取模组库：{error}"), theme::DANGER));
            return;
        }
        let Some((candidates, without_nexus)) = self
            .library
            .as_ref()
            .map(|library| mod_update_candidates(&library.store.packages))
        else {
            self.notice = Some(("模组库尚未加载，无法检查更新。".to_owned(), theme::DANGER));
            return;
        };
        if candidates.is_empty() {
            self.notice = Some((
                "模组库中没有带 Nexus 编号的模组，无法检查更新。请先导入包含 Nexus UpdateKeys 的模组。"
                    .to_owned(),
                theme::WARNING,
            ));
            return;
        }
        let Some(key) = key.map(str::trim).filter(|key| !key.is_empty()) else {
            self.notice = Some((
                "尚未配置 Nexus Mods API Key。请先在设置页配置并验证 API Key，再检查更新。"
                    .to_owned(),
                theme::WARNING,
            ));
            return;
        };

        let candidate_count = candidates.len();
        let key = key.to_owned();
        let (sender, receiver) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("lmm-update-check".to_owned())
            .spawn(move || {
                let report = build_mod_update_report(
                    &candidates,
                    without_nexus,
                    UPDATE_CHECK_BATCH_SIZE,
                    |ids| fetch_nexus_mod_versions(ids, &key),
                );
                let _ = sender.send(report);
            });
        match spawned {
            Ok(_) => {
                self.update_report = None;
                self.update_job = Some(ModUpdateJob {
                    receiver,
                    candidate_count,
                });
            }
            Err(error) => {
                self.notice = Some((format!("无法启动更新检查：{error}"), theme::DANGER));
            }
        }
    }

    fn refresh_candidates(&mut self) {
        let Some(library) = &self.library else {
            return;
        };
        match library.pending_archives() {
            Ok(candidates) => {
                self.candidates = candidates;
                self.candidate_error = None;
            }
            Err(error) => {
                self.candidates.clear();
                self.candidate_error = Some(error);
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, rect: Rect, game_dir: &Path, key: Option<&str>) {
        self.ensure_loaded();
        self.poll_update_check(ui.ctx());
        self.covers.set_key(key);
        self.covers.poll(ui.ctx());
        let checking_updates = self.update_job.as_ref().map(|job| job.candidate_count);
        if let Some(library) = self.library.as_ref() {
            let cover_ids: Vec<u64> = library
                .store
                .packages
                .iter()
                .filter_map(package_cover_mod_id)
                .collect();
            self.covers.prefetch(ui.ctx(), &cover_ids, key);
        }

        let compact = rect.height() < 660.0 || rect.width() < 720.0;
        let side_padding = if rect.width() < 620.0 { 24.0 } else { 40.0 };
        let top_padding = if compact { 24.0 } else { 40.0 };
        let width = (rect.width() - side_padding * 2.0)
            .clamp(360.0, 900.0)
            .min(rect.width() - 24.0);
        let container = Rect::from_min_size(
            pos2(rect.center().x - width / 2.0, rect.top() + top_padding),
            vec2(width, rect.height() - top_padding - 18.0),
        );
        let game_mods = game_dir.join("Mods");
        let mut action = ModAction::None;

        let _ = ui.scope_builder(
            UiBuilder::new()
                .max_rect(container)
                .layout(Layout::top_down(Align::LEFT)),
            |ui| {
                paint_mods_background(ui, rect);
                ui.set_width(width);
                let _ = ScrollArea::vertical()
                    .id_salt("mods_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            RichText::new("管理")
                                .font(theme::bold(30.0))
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("模组库保存完整文件和配置，游戏 Mods 只使用目录联接。")
                                .font(theme::regular(14.0))
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.add_space(if compact { 14.0 } else { 20.0 });

                        if let Some((notice, color)) = &self.notice {
                            status_line(ui, notice, *color);
                            ui.add_space(10.0);
                        }
                        if let Some(error) = &self.load_error {
                            error_card(ui, error, compact);
                            return;
                        }
                        let Some(library) = self.library.as_ref() else {
                            return;
                        };
                        library_overview(ui, library, &game_mods, compact, &mut action);
                        ui.add_space(16.0);
                        update_check_section(
                            ui,
                            checking_updates,
                            self.update_report.as_ref(),
                            compact,
                        );
                        library_section(
                            ui,
                            library,
                            &self.covers,
                            compact,
                            checking_updates,
                            &mut self.mod_query,
                            &mut action,
                        );
                        ui.add_space(6.0);
                    });
            },
        );

        if action != ModAction::None {
            self.handle_action(action, game_dir, key);
            ui.ctx().request_repaint();
        }
    }

    /// 扫描模组库中所有已导入组件的 i18n 目录，供汉化页检查和生成译文。
    pub(crate) fn localization_targets(&mut self) -> Result<Vec<LocalizationTarget>, String> {
        self.ensure_loaded();
        if let Some(error) = &self.load_error {
            return Err(error.clone());
        }
        let Some(library) = self.library.as_ref() else {
            return Err("模组库尚未加载。".to_owned());
        };
        let mut targets = Vec::new();
        let mut seen = HashSet::new();
        for package in &library.store.packages {
            let package_dir = library.library_dir.join(package.id.to_string());
            for component in &package.components {
                let component_dir = if component.relative_dir.is_empty() {
                    package_dir.clone()
                } else {
                    package_dir.join(&component.relative_dir)
                };
                let mut i18n_dirs = Vec::new();
                collect_i18n_directories(&component_dir, &mut i18n_dirs);
                for i18n_dir in i18n_dirs {
                    if !seen.insert(i18n_dir.clone()) {
                        continue;
                    }
                    targets.push(LocalizationTarget {
                        package_id: package.id,
                        package_name: package.name.clone(),
                        component_name: component.name.clone(),
                        unique_id: component.unique_id.clone(),
                        enabled: package.enabled,
                        i18n_dir,
                    });
                }
            }
        }
        targets.sort_by(|left, right| {
            left.package_id
                .cmp(&right.package_id)
                .then_with(|| left.i18n_dir.cmp(&right.i18n_dir))
        });
        Ok(targets)
    }

    /// 下载页的“待导入的下载”区域。导入结果与提示只属于下载页。
    pub fn show_pending_imports(&mut self, ui: &mut Ui, compact: bool) {
        self.ensure_loaded();
        self.refresh_candidates();
        if let Some((notice, color)) = &self.pending_notice {
            status_line(ui, notice, *color);
            ui.add_space(10.0);
        }
        if let Some(error) = &self.candidate_error {
            status_line(ui, error, theme::DANGER);
            ui.add_space(10.0);
        }
        if let Some(error) = &self.load_error {
            error_card(ui, error, compact);
            return;
        }
        if self.library.is_none() {
            return;
        }
        let mut action = ModAction::None;
        candidates_section(ui, &self.candidates, compact, &mut action);
        match action {
            ModAction::Import(path) => self.import_paths(&[path], false),
            ModAction::ImportAll => {
                let paths: Vec<PathBuf> = self
                    .candidates
                    .iter()
                    .map(|candidate| candidate.path.clone())
                    .collect();
                self.import_paths(&paths, true);
            }
            _ => {}
        }
        self.refresh_candidates();
    }

    /// 有待导入压缩包时下载页会把导入区放到更靠上的位置。
    pub fn has_pending_imports(&mut self) -> bool {
        self.ensure_loaded();
        self.refresh_candidates();
        !self.candidates.is_empty()
    }

    fn handle_action(&mut self, action: ModAction, game_dir: &Path, key: Option<&str>) {
        match action {
            ModAction::None => {}
            ModAction::Import(path) => self.import_paths(&[path], false),
            ModAction::ImportAll => {
                let paths: Vec<PathBuf> = self
                    .candidates
                    .iter()
                    .map(|candidate| candidate.path.clone())
                    .collect();
                self.import_paths(&paths, true);
            }
            ModAction::ImportLocal => self.pick_local_archive(),
            ModAction::Enable(id) => {
                if game_process_running() {
                    self.notice = Some((
                        "检测到星露谷或 SMAPI 正在运行。请先关闭游戏，再切换模组开关。".to_owned(),
                        theme::WARNING,
                    ));
                } else if let Some(library) = self.library.as_mut() {
                    match library.enable_package(id, game_dir) {
                        Ok(()) => {
                            self.notice = Some((
                                "模组已开启。游戏 Mods 中只创建目录联接，文件和配置仍保存在模组库。"
                                    .to_owned(),
                                theme::SUCCESS,
                            ));
                        }
                        Err(error) => self.notice = Some((error, theme::DANGER)),
                    }
                }
            }
            ModAction::Disable(id) => {
                if game_process_running() {
                    self.notice = Some((
                        "检测到星露谷或 SMAPI 正在运行。请先关闭游戏，再切换模组开关。".to_owned(),
                        theme::WARNING,
                    ));
                } else if let Some(library) = self.library.as_mut() {
                    match library.disable_package(id, game_dir) {
                        Ok(()) => {
                            self.notice = Some((
                                "模组已关闭。模组程序和配置仍完整保留在模组库中。".to_owned(),
                                theme::SUCCESS,
                            ));
                        }
                        Err(error) => self.notice = Some((error, theme::DANGER)),
                    }
                }
            }
            ModAction::EnableAll => {
                if game_process_running() {
                    self.notice = Some((
                        "检测到星露谷或 SMAPI 正在运行。请先关闭游戏，再批量切换模组开关。"
                            .to_owned(),
                        theme::WARNING,
                    ));
                } else if let Some(library) = self.library.as_mut() {
                    let result = library.enable_all_packages(game_dir);
                    self.notice = Some(bulk_toggle_notice(&result, true));
                }
            }
            ModAction::DisableAll => {
                if game_process_running() {
                    self.notice = Some((
                        "检测到星露谷或 SMAPI 正在运行。请先关闭游戏，再批量切换模组开关。"
                            .to_owned(),
                        theme::WARNING,
                    ));
                } else if let Some(library) = self.library.as_mut() {
                    let result = library.disable_all_packages(game_dir);
                    self.notice = Some(bulk_toggle_notice(&result, false));
                }
            }
            ModAction::CheckUpdates => self.start_update_check(key),
            ModAction::Remove(id) => {
                let mut removed = false;
                if let Some(library) = self.library.as_mut() {
                    match library.remove_package(id) {
                        Ok(()) => {
                            self.notice = Some((
                                "已从模组库移除，下载文件夹中的原始压缩包仍然保留。".to_owned(),
                                theme::SUCCESS,
                            ));
                            removed = true;
                        }
                        Err(error) => self.notice = Some((error, theme::DANGER)),
                    }
                }
                if removed {
                    self.clear_update_check();
                }
            }
            ModAction::OpenFolder(id) => {
                let folder = self
                    .library
                    .as_ref()
                    .and_then(|library| package_library_directory(library, id));
                self.open_folder_or_notice(
                    folder,
                    "没有找到这个模组在模组库中的文件夹，可能已被手动移动或删除。",
                );
            }
            ModAction::OpenLibrary => {
                let folder = self
                    .library
                    .as_ref()
                    .map(|library| library.library_dir.clone());
                self.open_folder_or_notice(folder, "模组库文件夹尚未创建。");
            }
            ModAction::OpenGameMods => {
                self.open_folder_or_notice(Some(game_dir.join("Mods")), "游戏 Mods 文件夹不存在。");
            }
        }
        self.refresh_candidates();
    }

    fn open_folder_or_notice(&mut self, folder: Option<PathBuf>, missing_message: &str) {
        match folder {
            Some(folder) if folder.is_dir() => {
                if let Err(error) = open_in_file_manager(&folder) {
                    self.notice = Some((error, theme::DANGER));
                }
            }
            _ => self.notice = Some((missing_message.to_owned(), theme::DANGER)),
        }
    }

    fn import_paths(&mut self, paths: &[PathBuf], all: bool) {
        let (text, color) = self.import_paths_summary(paths, all);
        self.pending_notice = Some((text, color));
    }

    fn pick_local_archive(&mut self) {
        let initial = self
            .library
            .as_ref()
            .map(|library| {
                if library.downloads_dir.is_dir() {
                    library.downloads_dir.clone()
                } else {
                    library.root.clone()
                }
            })
            .unwrap_or_default();
        match crate::file_dialog::pick_zip_file(
            &initial,
            "选择要导入的模组压缩包",
            "SMAPI 模组压缩包",
        ) {
            Ok(Some(path)) => self.import_local_archive(&path),
            Ok(None) => {}
            Err(error) => {
                self.notice = Some((
                    format!("无法打开模组压缩包选择窗口：{error}"),
                    theme::DANGER,
                ));
            }
        }
    }

    fn import_local_archive(&mut self, path: &Path) {
        self.ensure_loaded();
        if let Some(error) = &self.load_error {
            self.notice = Some((format!("导入失败：{error}"), theme::DANGER));
            return;
        }
        let (text, color) = self.import_paths_summary(&[path.to_path_buf()], false);
        self.notice = Some((text, color));
    }

    /// 导入制作工坊刚生成的模组包，并把结果留在管理页提示中。
    pub(crate) fn import_generated_archive(&mut self, path: &Path) -> Result<String, String> {
        self.ensure_loaded();
        if let Some(error) = &self.load_error {
            let error = error.clone();
            self.notice = Some((format!("导入失败：{error}"), theme::DANGER));
            return Err(error);
        }
        let result = match self.library.as_mut() {
            Some(library) => library.import_archive(path).map(|outcome| outcome.name),
            None => Err("模组库尚未加载。".to_owned()),
        };
        match &result {
            Ok(name) => {
                self.notice = Some((
                    format!("已把“{name}”导入模组库，开关默认关闭。"),
                    theme::SUCCESS,
                ));
            }
            Err(error) => {
                self.notice = Some((format!("导入失败：{error}"), theme::DANGER));
            }
        }
        if result.is_ok() {
            self.clear_update_check();
        }
        self.refresh_candidates();
        result
    }

    fn import_paths_summary(&mut self, paths: &[PathBuf], all: bool) -> (String, Color32) {
        let mut imported = 0usize;
        let mut imported_names = Vec::new();
        let mut updated = Vec::new();
        let mut warnings = Vec::new();
        let mut failures = Vec::new();
        if let Some(library) = self.library.as_mut() {
            for path in paths {
                match library.import_archive(path) {
                    Ok(outcome) => {
                        imported += 1;
                        if let Some(warning) = outcome.warning.clone() {
                            warnings.push(warning);
                        }
                        if outcome.updated {
                            updated.push(outcome);
                        } else {
                            imported_names.push(outcome.name);
                        }
                    }
                    Err(error) => {
                        let label = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string());
                        failures.push(format!("{label}：{error}"));
                    }
                }
            }
        }
        let (mut text, mut color) = if failures.is_empty() {
            if imported == 0 {
                ("没有可导入的模组压缩包。".to_owned(), theme::WARNING)
            } else if !updated.is_empty() && all {
                if updated.len() == imported {
                    (
                        format!("已把 {imported} 个模组更新到新版本，配置与开关状态已保留。"),
                        theme::SUCCESS,
                    )
                } else {
                    (
                        format!(
                            "已导入 {imported} 个模组包，其中 {} 个已更新，配置与开关状态已保留。",
                            updated.len()
                        ),
                        theme::SUCCESS,
                    )
                }
            } else if !updated.is_empty() {
                if updated.len() == imported && imported == 1 {
                    (
                        format!(
                            "已把“{}”更新到 {}，配置与开关状态已保留。",
                            updated[0].name, updated[0].version
                        ),
                        theme::SUCCESS,
                    )
                } else {
                    (
                        format!(
                            "已导入 {imported} 个模组包，其中 {} 个已更新，配置与开关状态已保留。",
                            updated.len()
                        ),
                        theme::SUCCESS,
                    )
                }
            } else if all {
                (
                    format!("已把 {imported} 个模组包导入模组库。"),
                    theme::SUCCESS,
                )
            } else {
                (
                    format!("已把“{}”导入模组库。", imported_names.join("、")),
                    theme::SUCCESS,
                )
            }
        } else {
            let summary = if imported > 0 {
                if updated.is_empty() {
                    format!(
                        "已导入 {imported} 个，{} 个失败：{}",
                        failures.len(),
                        failures.join("；")
                    )
                } else {
                    format!(
                        "已导入或更新 {imported} 个，{} 个失败：{}",
                        failures.len(),
                        failures.join("；")
                    )
                }
            } else {
                format!("导入失败：{}", failures.join("；"))
            };
            (summary, theme::DANGER)
        };
        if !warnings.is_empty() {
            text.push('；');
            text.push_str(&warnings.join("；"));
            if color == theme::SUCCESS {
                color = theme::WARNING;
            }
        }
        if imported > 0 {
            self.clear_update_check();
        }
        (text, color)
    }
}

fn paint_mods_background(ui: &Ui, rect: Rect) {
    let painter = ui.painter();
    painter.circle_filled(
        pos2(rect.right() - 20.0, rect.top() + 8.0),
        224.0,
        Color32::from_rgba_unmultiplied(108, 92, 238, 10),
    );
    painter.circle_stroke(
        pos2(rect.left() + 36.0, rect.bottom() - 30.0),
        160.0,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(108, 92, 238, 20)),
    );
    painter.circle_filled(
        pos2(rect.left() + 178.0, rect.bottom() - 92.0),
        5.0,
        Color32::from_rgba_unmultiplied(108, 92, 238, 34),
    );
}

fn bulk_toggle_notice(result: &BulkToggleResult, enabling: bool) -> (String, Color32) {
    let details = result
        .failures
        .iter()
        .map(|(name, error)| format!("{name}：{error}"))
        .collect::<Vec<_>>()
        .join("；");
    if enabling {
        if result.failures.is_empty() {
            if result.changed == 0 {
                ("没有需要启用的模组。".to_owned(), theme::WARNING)
            } else {
                (
                    format!(
                        "已启用 {} 个模组。游戏 Mods 中只创建目录联接，文件和配置仍保留在模组库。",
                        result.changed
                    ),
                    theme::SUCCESS,
                )
            }
        } else if result.changed > 0 {
            (
                format!(
                    "已启用 {} 个模组，{} 个未能启用：{details}",
                    result.changed,
                    result.failures.len()
                ),
                theme::WARNING,
            )
        } else {
            (format!("未能启用任何模组：{details}"), theme::DANGER)
        }
    } else if result.failures.is_empty() {
        if result.changed == 0 {
            ("没有需要停用的模组。".to_owned(), theme::WARNING)
        } else {
            (
                format!(
                    "已停用 {} 个模组。模组程序和配置仍保留在模组库。",
                    result.changed
                ),
                theme::SUCCESS,
            )
        }
    } else if result.changed > 0 {
        (
            format!(
                "已停用 {} 个模组，{} 个未能停用：{details}",
                result.changed,
                result.failures.len()
            ),
            theme::WARNING,
        )
    } else {
        (format!("未能停用任何模组：{details}"), theme::DANGER)
    }
}

fn mod_update_candidates(packages: &[ModPackage]) -> (Vec<ModUpdateCandidate>, usize) {
    let mut candidates = Vec::new();
    let mut without_nexus = 0usize;
    for package in packages {
        match package
            .components
            .iter()
            .find_map(|component| component.nexus_mod_id.map(|id| (component, id)))
        {
            Some((component, nexus_mod_id)) => candidates.push(ModUpdateCandidate {
                package_id: package.id,
                package_name: package.name.clone(),
                installed_version: if component.version.trim().is_empty() {
                    package.version.clone()
                } else {
                    component.version.clone()
                },
                nexus_mod_id,
            }),
            None => without_nexus += 1,
        }
    }
    (candidates, without_nexus)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ComparableVersion {
    numbers: Vec<u64>,
    prerelease: Vec<VersionIdentifier>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VersionIdentifier {
    Numeric(u64),
    Text(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VersionComparison {
    NexusNewer,
    Same,
    LocalNewer,
    Unknown,
}

fn parse_comparable_version(raw: &str) -> Option<ComparableVersion> {
    let raw = raw.trim();
    let raw = raw
        .strip_prefix('v')
        .or_else(|| raw.strip_prefix('V'))
        .unwrap_or(raw);
    let main = match raw.split_once('+') {
        Some((main, build)) => {
            if build.is_empty()
                || !build
                    .split('.')
                    .all(|part| !part.is_empty() && is_semver_identifier(part))
            {
                return None;
            }
            main
        }
        None => raw,
    };
    let (core, prerelease) = match main.split_once('-') {
        Some((core, prerelease)) => {
            if prerelease.is_empty() {
                return None;
            }
            (core, Some(prerelease))
        }
        None => (main, None),
    };
    if core.is_empty() {
        return None;
    }
    let mut numbers = Vec::new();
    for part in core.split('.') {
        if part.is_empty() || !part.chars().all(|character| character.is_ascii_digit()) {
            return None;
        }
        numbers.push(part.parse::<u64>().ok()?);
    }
    while numbers.len() > 1 && numbers.last() == Some(&0) {
        numbers.pop();
    }

    let mut identifiers = Vec::new();
    if let Some(prerelease) = prerelease {
        for part in prerelease.split('.') {
            if part.is_empty() || !is_semver_identifier(part) {
                return None;
            }
            if part.chars().all(|character| character.is_ascii_digit()) {
                identifiers.push(VersionIdentifier::Numeric(part.parse::<u64>().ok()?));
            } else {
                identifiers.push(VersionIdentifier::Text(part.to_owned()));
            }
        }
    }
    Some(ComparableVersion {
        numbers,
        prerelease: identifiers,
    })
}

fn is_semver_identifier(part: &str) -> bool {
    part.chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '-')
}

fn compare_comparable_versions(
    installed: &ComparableVersion,
    nexus: &ComparableVersion,
) -> Ordering {
    match installed.numbers.cmp(&nexus.numbers) {
        Ordering::Equal => compare_prerelease(&installed.prerelease, &nexus.prerelease),
        ordering => ordering,
    }
}

fn compare_prerelease(installed: &[VersionIdentifier], nexus: &[VersionIdentifier]) -> Ordering {
    match (installed.is_empty(), nexus.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    for (left, right) in installed.iter().zip(nexus) {
        let ordering = match (left, right) {
            (VersionIdentifier::Numeric(left), VersionIdentifier::Numeric(right)) => {
                left.cmp(right)
            }
            (VersionIdentifier::Text(left), VersionIdentifier::Text(right)) => {
                left.as_bytes().cmp(right.as_bytes())
            }
            (VersionIdentifier::Numeric(_), VersionIdentifier::Text(_)) => Ordering::Less,
            (VersionIdentifier::Text(_), VersionIdentifier::Numeric(_)) => Ordering::Greater,
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    installed.len().cmp(&nexus.len())
}

/// 比较已安装版本与 Nexus 当前文件版本。无法解析时返回 `Unknown`，不把它当作有更新。
fn compare_installed_with_nexus(installed: &str, nexus: &str) -> VersionComparison {
    let (Some(installed), Some(nexus)) = (
        parse_comparable_version(installed),
        parse_comparable_version(nexus),
    ) else {
        return VersionComparison::Unknown;
    };
    match compare_comparable_versions(&installed, &nexus) {
        Ordering::Less => VersionComparison::NexusNewer,
        Ordering::Equal => VersionComparison::Same,
        Ordering::Greater => VersionComparison::LocalNewer,
    }
}

fn build_mod_update_report(
    candidates: &[ModUpdateCandidate],
    without_nexus: usize,
    batch_size: usize,
    mut fetch: impl FnMut(&[u64]) -> Result<Vec<NexusModVersion>, String>,
) -> ModUpdateReport {
    let mut report = ModUpdateReport {
        checked: candidates.len(),
        without_nexus,
        ..ModUpdateReport::default()
    };
    let mut mod_ids = Vec::new();
    let mut known_ids = HashSet::new();
    for candidate in candidates {
        if known_ids.insert(candidate.nexus_mod_id) {
            mod_ids.push(candidate.nexus_mod_id);
        }
    }

    let mut versions = HashMap::new();
    let mut failed_ids = HashSet::new();
    for chunk in mod_ids.chunks(batch_size.max(1)) {
        match fetch(chunk) {
            Ok(nodes) => {
                for node in nodes {
                    if known_ids.contains(&node.mod_id) {
                        versions
                            .entry(node.mod_id)
                            .or_insert_with(|| node.version.trim().to_owned());
                    }
                }
            }
            Err(error) => {
                failed_ids.extend(chunk.iter().copied());
                if !report.errors.contains(&error) {
                    report.errors.push(error);
                }
            }
        }
    }

    for candidate in candidates {
        if failed_ids.contains(&candidate.nexus_mod_id) {
            report.failed += 1;
            continue;
        }
        let nexus_version = versions
            .get(&candidate.nexus_mod_id)
            .cloned()
            .filter(|version| !version.is_empty());
        let entry = ModUpdateEntry {
            package_id: candidate.package_id,
            package_name: candidate.package_name.clone(),
            installed_version: candidate.installed_version.clone(),
            nexus_version,
            nexus_mod_id: candidate.nexus_mod_id,
        };
        let Some(nexus_version) = entry.nexus_version.clone() else {
            report.unknown.push(entry);
            continue;
        };
        match compare_installed_with_nexus(&candidate.installed_version, &nexus_version) {
            VersionComparison::NexusNewer => report.updates.push(entry),
            VersionComparison::Same => report.up_to_date += 1,
            VersionComparison::LocalNewer => report.local_newer += 1,
            VersionComparison::Unknown => report.unknown.push(entry),
        }
    }
    report
}

fn status_line(ui: &mut Ui, text: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (dot_rect, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
        ui.painter()
            .circle_filled(pos2(dot_rect.left() + 4.0, dot_rect.center().y), 3.0, color);
        ui.add(
            Label::new(RichText::new(text).font(theme::regular(13.0)).color(color))
                .wrap_mode(TextWrapMode::Wrap),
        );
    });
}

fn error_card(ui: &mut Ui, error: &str, compact: bool) {
    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(
            Label::new(
                RichText::new(format!("无法读取模组库：{error}"))
                    .font(theme::regular(13.0))
                    .color(theme::DANGER),
            )
            .wrap_mode(TextWrapMode::Wrap),
        );
    });
}

fn library_overview(
    ui: &mut Ui,
    library: &ModLibrary,
    game_mods: &Path,
    compact: bool,
    action: &mut ModAction,
) {
    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("模组库")
                        .font(theme::bold(18.0))
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(format!("共 {} 个模组包", library.store.packages.len()))
                        .font(theme::regular(12.5))
                        .color(theme::TEXT_SECONDARY),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                pill_badge(
                    ui,
                    "配置保留",
                    theme::SUCCESS,
                    Color32::from_rgb(232, 247, 241),
                    Color32::from_rgb(34, 166, 123),
                );
            });
        });
        ui.add_space(10.0);
        path_line(
            ui,
            "模组库",
            &library.library_dir,
            Id::unique("mods_open_library_folder"),
            ModAction::OpenLibrary,
            action,
        );
        ui.add_space(2.0);
        path_line(
            ui,
            "游戏 Mods",
            game_mods,
            Id::unique("mods_open_game_mods_folder"),
            ModAction::OpenGameMods,
            action,
        );
        ui.add_space(8.0);
        ui.add(
            Label::new(
                RichText::new(
                    "打开开关会在游戏 Mods 中创建目录联接；关闭开关只移除 LMM 创建的联接，模组文件和 config.json 都保留在模组库。切换开关前请先关闭游戏。",
                )
                .font(theme::regular(12.5))
                .color(theme::TEXT_SECONDARY),
            )
            .wrap_mode(TextWrapMode::Wrap),
        );
    });
}

fn update_check_section(
    ui: &mut Ui,
    checking_updates: Option<usize>,
    report: Option<&ModUpdateReport>,
    compact: bool,
) {
    let (badge, foreground, background, dot) = if checking_updates.is_some() {
        (
            "检查中",
            theme::ACCENT,
            Color32::from_rgb(240, 238, 255),
            theme::ACCENT,
        )
    } else if let Some(report) = report {
        update_report_badge(report)
    } else {
        return;
    };

    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("更新检查")
                        .font(theme::bold(18.0))
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new("通过 Nexus Mods 比较已安装版本；只检查，不自动下载或安装。")
                        .font(theme::regular(12.5))
                        .color(theme::TEXT_SECONDARY),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                pill_badge(ui, badge, foreground, background, dot);
            });
        });

        if let Some(count) = checking_updates {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(16.0).color(theme::ACCENT));
                ui.add(
                    Label::new(
                        RichText::new(format!("正在检查 {count} 个模组的更新…"))
                            .font(theme::regular(13.0))
                            .color(theme::TEXT_SECONDARY),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
            });
        } else if let Some(report) = report {
            ui.add_space(8.0);
            ui.add(
                Label::new(
                    RichText::new(format!(
                        "已检查 {} 个模组：{} 个可更新，{} 个已是最新，{} 个本地版本更高，{} 个需要确认，{} 个检查失败。",
                        report.checked,
                        report.updates.len(),
                        report.up_to_date,
                        report.local_newer,
                        report.unknown.len(),
                        report.failed
                    ))
                    .font(theme::regular(13.0))
                    .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
            if report.without_nexus > 0 {
                ui.label(
                    RichText::new(format!(
                        "另有 {} 个模组没有 Nexus 编号，未参与检查。",
                        report.without_nexus
                    ))
                    .font(theme::regular(12.0))
                    .color(theme::TEXT_MUTED),
                );
            }
            if !report.errors.is_empty() {
                ui.add_space(6.0);
                for error in &report.errors {
                    status_line(ui, error, theme::DANGER);
                }
            }
            if !report.updates.is_empty() {
                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!("可更新（{}）", report.updates.len()))
                        .font(theme::bold(13.5))
                        .color(theme::TEXT_PRIMARY),
                );
                ui.add_space(2.0);
                for entry in &report.updates {
                    update_entry_row(ui, entry);
                    ui.add_space(6.0);
                }
            }
            if !report.unknown.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("需要确认（{}）", report.unknown.len()))
                        .font(theme::bold(13.5))
                        .color(theme::TEXT_PRIMARY),
                );
                ui.add_space(2.0);
                for entry in &report.unknown {
                    let detail = match &entry.nexus_version {
                        Some(version) => format!(
                            "已安装 v{}，Nexus v{}，版本格式无法自动比较。",
                            entry.installed_version, version
                        ),
                        None => format!(
                            "已安装 v{}，Nexus 未返回该模组的版本信息。",
                            entry.installed_version
                        ),
                    };
                    ui.add(
                        Label::new(
                            RichText::new(format!("{}：{detail}", entry.package_name))
                                .font(theme::regular(12.5))
                                .color(theme::TEXT_SECONDARY),
                        )
                        .wrap_mode(TextWrapMode::Wrap),
                    );
                    ui.add_space(3.0);
                }
            }
        }
    });
    ui.add_space(16.0);
}

fn update_report_badge(report: &ModUpdateReport) -> (&'static str, Color32, Color32, Color32) {
    if !report.updates.is_empty() {
        (
            "发现更新",
            theme::WARNING,
            Color32::from_rgb(255, 246, 224),
            Color32::from_rgb(217, 146, 30),
        )
    } else if report.checked > 0 && report.failed == report.checked {
        (
            "检查失败",
            theme::DANGER,
            Color32::from_rgb(253, 236, 236),
            theme::DANGER,
        )
    } else if report.failed > 0 {
        (
            "部分失败",
            theme::WARNING,
            Color32::from_rgb(255, 246, 224),
            Color32::from_rgb(217, 146, 30),
        )
    } else if !report.unknown.is_empty() {
        (
            "需要确认",
            theme::WARNING,
            Color32::from_rgb(255, 246, 224),
            Color32::from_rgb(217, 146, 30),
        )
    } else {
        (
            "没有发现更新",
            theme::SUCCESS,
            Color32::from_rgb(232, 247, 241),
            Color32::from_rgb(34, 166, 123),
        )
    }
}

fn update_entry_row(ui: &mut Ui, entry: &ModUpdateEntry) {
    Frame::new()
        .fill(Color32::from_rgb(249, 248, 255))
        .stroke(Stroke::new(1.0, Color32::from_rgb(230, 226, 247)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(
                        Label::new(
                            RichText::new(&entry.package_name)
                                .font(theme::bold(13.5))
                                .color(theme::TEXT_PRIMARY),
                        )
                        .wrap_mode(TextWrapMode::Wrap),
                    );
                    ui.label(
                        RichText::new(format!(
                            "已安装 v{} → Nexus v{}",
                            entry.installed_version,
                            entry.nexus_version.as_deref().unwrap_or("未知")
                        ))
                        .font(theme::regular(12.5))
                        .color(theme::TEXT_SECONDARY),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_button(
                        ui,
                        Id::unique(("mods_update_open_files", entry.package_id)),
                        "打开文件页",
                        true,
                    ) {
                        ui.ctx()
                            .open_url(OpenUrl::new_tab(nexus_mod_files_url(entry.nexus_mod_id)));
                    }
                });
            });
        });
}

fn nexus_mod_files_url(mod_id: u64) -> String {
    format!("https://www.nexusmods.com/stardewvalley/mods/{mod_id}?tab=files")
}

fn path_line(
    ui: &mut Ui,
    label: &str,
    path: &Path,
    button_id: Id,
    open_action: ModAction,
    action: &mut ModAction,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let available = path.is_dir();
        let tooltip = if available {
            format!("打开{label}文件夹")
        } else {
            format!("{label}文件夹不存在")
        };
        if folder_shortcut_button(ui, button_id, available, &tooltip) {
            *action = open_action;
        }
        ui.add(
            Label::new(
                RichText::new(format!("{label}：{}", path.display()))
                    .font(theme::regular(12.5))
                    .color(theme::TEXT_SECONDARY),
            )
            .wrap_mode(TextWrapMode::Wrap),
        );
    });
}

pub(crate) fn folder_shortcut_button(ui: &mut Ui, id: Id, enabled: bool, tooltip: &str) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
    let response = ui.interact(
        rect,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let hover = if enabled {
        ui.ctx().animate_bool_with_time(
            response.id.with("folder_shortcut"),
            response.hovered(),
            0.10,
        )
    } else {
        0.0
    };
    let background = if enabled {
        theme::mix(
            Color32::from_rgb(243, 241, 253),
            Color32::from_rgb(228, 223, 249),
            hover,
        )
    } else {
        Color32::from_rgb(243, 244, 248)
    };
    let color = if enabled {
        theme::ACCENT
    } else {
        Color32::from_rgb(168, 174, 188)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(8), background);
    icons::paint_folder_icon(painter, rect.center(), color);
    let response = if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    };
    response.on_hover_text(tooltip).clicked()
}

fn package_cover_mod_id(package: &ModPackage) -> Option<u64> {
    package
        .components
        .iter()
        .find_map(|component| component.nexus_mod_id)
}

fn package_library_directory(library: &ModLibrary, id: u64) -> Option<PathBuf> {
    let package = library
        .store
        .packages
        .iter()
        .find(|package| package.id == id)?;
    if package.components.len() == 1 {
        Some(component_directory(
            &library.library_dir,
            package,
            &package.components[0],
        ))
    } else {
        Some(library.library_dir.join(package.id.to_string()))
    }
}

fn library_section(
    ui: &mut Ui,
    library: &ModLibrary,
    covers: &ModCoverCache,
    compact: bool,
    checking_updates: Option<usize>,
    query: &mut String,
    action: &mut ModAction,
) {
    let enabled_count = library
        .store
        .packages
        .iter()
        .filter(|package| package.enabled)
        .count();
    let disabled_count = library.store.packages.len().saturating_sub(enabled_count);
    let checkable_count = library
        .store
        .packages
        .iter()
        .filter(|package| package_cover_mod_id(package).is_some())
        .count();
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("已导入的模组")
                .font(theme::bold(18.0))
                .color(theme::TEXT_PRIMARY),
        );
        ui.label(
            RichText::new(format!("共 {} 个", library.store.packages.len()))
                .font(theme::regular(12.5))
                .color(theme::TEXT_SECONDARY),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if small_button(
                ui,
                Id::unique(MODS_DISABLE_ALL_BUTTON_ID),
                "全部停用",
                enabled_count > 0,
            ) {
                *action = ModAction::DisableAll;
            }
            if small_button(
                ui,
                Id::unique(MODS_ENABLE_ALL_BUTTON_ID),
                "全部启用",
                disabled_count > 0,
            ) {
                *action = ModAction::EnableAll;
            }
            if small_button(
                ui,
                Id::unique(MODS_CHECK_UPDATES_BUTTON_ID),
                "检查更新",
                checking_updates.is_none() && checkable_count > 0,
            ) {
                *action = ModAction::CheckUpdates;
            }
        });
    });
    if library.store.packages.is_empty() {
        ui.add_space(10.0);
        settings_card_frame(compact).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("模组库还是空的")
                    .font(theme::bold(17.0))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            ui.add(
                Label::new(
                    RichText::new(
                        "点击“导入模组”选择本地压缩包，或到“下载”页导入下载文件夹中的模组压缩包，再回到这里打开卡片上的开关即可部署到游戏。导入的模组默认关闭，下载的文件会先留在 Downloads，不会自动安装。",
                    )
                    .font(theme::regular(13.0))
                    .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 42.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    if action_button(
                        ui,
                        Id::unique(MODS_IMPORT_LOCAL_BUTTON_ID),
                        "导入模组",
                        ButtonKind::Primary,
                        true,
                    ) {
                        *action = ModAction::ImportLocal;
                    }
                },
            );
        });
        return;
    }
    ui.add_space(9.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let clear_reserved = if query.is_empty() { 0.0 } else { 64.0 };
        let import_width = action_button_size(ui, "导入模组", ButtonKind::Primary).x;
        let gap_width = if query.is_empty() { 8.0 } else { 16.0 };
        let hint_width = ui
            .painter()
            .layout_no_wrap(
                MOD_SEARCH_HINT.to_owned(),
                theme::regular(14.0),
                theme::TEXT_MUTED,
            )
            .size()
            .x;
        let desired_search_width = (hint_width + 24.0 + MOD_SEARCH_EXTRA_WIDTH).max(200.0);
        let max_search_width =
            (ui.available_width() - clear_reserved - import_width - gap_width).max(160.0);
        let search_width = desired_search_width.min(max_search_width);
        mod_search_field(ui, query, search_width);
        if !query.is_empty()
            && small_button(ui, Id::unique(MODS_SEARCH_CLEAR_BUTTON_ID), "清空", true)
        {
            query.clear();
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if action_button(
                ui,
                Id::unique(MODS_IMPORT_LOCAL_BUTTON_ID),
                "导入模组",
                ButtonKind::Primary,
                true,
            ) {
                *action = ModAction::ImportLocal;
            }
        });
    });
    ui.add_space(10.0);
    let total = library.store.packages.len();
    let terms = mod_search_terms(query);
    let searching = !terms.is_empty();
    let packages: Vec<&ModPackage> = library
        .store
        .packages
        .iter()
        .rev()
        .filter(|package| package_matches_search(package, &terms))
        .collect();
    if searching {
        ui.label(
            RichText::new(format!("找到 {} / {total} 个模组", packages.len()))
                .font(theme::regular(12.5))
                .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(10.0);
    }
    if packages.is_empty() {
        let mut clear_requested = false;
        settings_card_frame(compact).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("没有找到匹配的模组")
                    .font(theme::bold(17.0))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            ui.add(
                Label::new(
                    RichText::new(format!(
                        "没有找到与“{}”匹配的模组。可以搜索名称、作者、版本、UniqueID 或组件名，多个关键词用空格分隔。",
                        query.trim()
                    ))
                    .font(theme::regular(13.0))
                    .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 42.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    if action_button(
                        ui,
                        Id::unique(MODS_EMPTY_SEARCH_CLEAR_BUTTON_ID),
                        "清空搜索",
                        ButtonKind::Primary,
                        true,
                    ) {
                        clear_requested = true;
                    }
                },
            );
        });
        if clear_requested {
            query.clear();
        }
        return;
    }
    let columns = mods_grid_columns(ui.available_width());
    let card_width = mods_grid_card_width(ui.available_width(), columns);
    let card_height = mods_grid_card_height(card_width);
    for row in packages.chunks(columns) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = MOD_GRID_GAP;
            for package in row {
                let cover = covers.state(package_cover_mod_id(package), covers.has_key);
                package_grid_card(ui, package, cover, card_width, card_height, action);
            }
        });
        ui.add_space(MOD_GRID_GAP);
    }
}

fn mod_search_field(ui: &mut Ui, query: &mut String, width: f32) {
    let input_id = Id::unique(MODS_SEARCH_INPUT_ID);
    let focused = ui.memory(|memory| memory.has_focus(input_id));
    ui.allocate_ui_with_layout(
        vec2(width, MOD_SEARCH_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            Frame::new()
                .fill(if focused {
                    theme::CARD_BG
                } else {
                    theme::FIELD_BG
                })
                .stroke(Stroke::new(
                    if focused { 1.5 } else { 1.0 },
                    if focused {
                        theme::ACCENT
                    } else {
                        theme::FIELD_BORDER
                    },
                ))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.set_width((width - 24.0).max(80.0));
                    ui.add(
                        TextEdit::singleline(query)
                            .id(input_id)
                            .frame(Frame::NONE)
                            .font(theme::regular(14.0))
                            .text_color(theme::TEXT_PRIMARY)
                            .hint_text(
                                RichText::new(MOD_SEARCH_HINT)
                                    .font(theme::regular(14.0))
                                    .color(theme::TEXT_MUTED),
                            )
                            .margin(Margin::ZERO)
                            .desired_width(f32::INFINITY)
                            .char_limit(160),
                    );
                });
        },
    );
}

fn mod_search_terms(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

fn package_matches_search(package: &ModPackage, terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let mut haystack = String::new();
    for value in [&package.name, &package.author, &package.version] {
        haystack.push_str(value);
        haystack.push('\n');
    }
    for component in &package.components {
        for value in [
            &component.name,
            &component.author,
            &component.version,
            &component.unique_id,
        ] {
            haystack.push_str(value);
            haystack.push('\n');
        }
        if let Some(mod_id) = component.nexus_mod_id {
            haystack.push_str(&mod_id.to_string());
            haystack.push('\n');
        }
    }
    let haystack = haystack.to_lowercase();
    terms.iter().all(|term| haystack.contains(term))
}

fn mods_grid_columns(width: f32) -> usize {
    if width >= 720.0 {
        3
    } else if width >= 460.0 {
        2
    } else {
        1
    }
}

fn mods_grid_card_width(width: f32, columns: usize) -> f32 {
    let gap_total = MOD_GRID_GAP * columns.saturating_sub(1) as f32;
    ((width - gap_total) / columns.max(1) as f32)
        .max(210.0)
        .floor()
}

fn mods_grid_card_height(card_width: f32) -> f32 {
    let inner_width = (card_width - 20.0).max(100.0);
    let cover_height = (inner_width / MOD_COVER_ASPECT).round();
    20.0 + cover_height + 10.0 + 42.0 + 2.0 + 18.0 + 2.0 + 18.0 + 10.0 + 28.0
}

fn package_grid_card(
    ui: &mut Ui,
    package: &ModPackage,
    cover: CoverState<'_>,
    card_width: f32,
    card_height: f32,
    action: &mut ModAction,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(card_width, card_height), Sense::hover());
    let hovered = ui.rect_contains_pointer(rect);
    let hover =
        ui.ctx()
            .animate_bool_with_time(Id::unique(("mods_card_hover", package.id)), hovered, 0.12);
    let fill = theme::mix(theme::CARD_BG, Color32::from_rgb(247, 246, 255), hover);
    let border = theme::mix(theme::CARD_BORDER, Color32::from_rgb(188, 181, 240), hover);
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(18), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(18),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    let inner_rect = rect.shrink(10.0);
    let _ = ui.scope_builder(
        UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::top_down(Align::LEFT)),
        |ui| {
            ui.set_width(inner_rect.width());
            let cover_size = vec2(
                inner_rect.width(),
                (inner_rect.width() / MOD_COVER_ASPECT).round(),
            );
            let (cover_rect, _) = ui.allocate_exact_size(cover_size, Sense::hover());
            draw_package_cover(ui, cover_rect, cover);

            let folder_rect = Rect::from_min_size(
                pos2(cover_rect.right() - 42.0, cover_rect.top() + 8.0),
                vec2(34.0, 34.0),
            );
            let mut overlay = ui.new_child(
                UiBuilder::new()
                    .max_rect(cover_rect)
                    .layout(Layout::top_down(Align::LEFT)),
            );
            if overlay
                .put(
                    folder_rect,
                    ModIconButton::folder(Id::unique(("mods_open_folder", package.id))),
                )
                .clicked()
            {
                *action = ModAction::OpenFolder(package.id);
            }
            if !package.enabled {
                let remove_rect = folder_rect.translate(vec2(-42.0, 0.0));
                if overlay
                    .put(
                        remove_rect,
                        ModIconButton::remove(Id::unique(("mods_remove", package.id))),
                    )
                    .clicked()
                {
                    *action = ModAction::Remove(package.id);
                }
            }

            ui.add_space(10.0);
            ui.allocate_ui_with_layout(
                vec2(inner_rect.width(), 42.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_width(inner_rect.width());
                    clamped_text(ui, &package.name, theme::bold(15.5), theme::TEXT_PRIMARY, 2);
                },
            );
            ui.add_space(2.0);
            let mut meta_parts = Vec::new();
            if !package.version.is_empty() {
                meta_parts.push(format!("v{}", package.version));
            }
            if !package.author.is_empty() {
                meta_parts.push(package.author.clone());
            }
            ui.allocate_ui_with_layout(
                vec2(inner_rect.width(), 18.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_width(inner_rect.width());
                    clamped_text(
                        ui,
                        &meta_parts.join(" · "),
                        theme::regular(12.0),
                        theme::TEXT_SECONDARY,
                        1,
                    );
                },
            );
            ui.add_space(2.0);
            let detail = if package.components.len() == 1 {
                format!("UniqueID：{}", package.components[0].unique_id)
            } else {
                format!("包含 {} 个 SMAPI 模组", package.components.len())
            };
            ui.allocate_ui_with_layout(
                vec2(inner_rect.width(), 18.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_width(inner_rect.width());
                    clamped_text(ui, &detail, theme::regular(11.5), theme::TEXT_MUTED, 1);
                },
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("模组开关")
                        .font(theme::regular(12.5))
                        .color(theme::TEXT_SECONDARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let response = ui.add(PillSwitch::new(
                        package.enabled,
                        Id::unique(("mods_toggle", package.id)),
                    ));
                    if response.clicked() {
                        *action = if package.enabled {
                            ModAction::Disable(package.id)
                        } else {
                            ModAction::Enable(package.id)
                        };
                    }
                });
            });
        },
    );
}

fn draw_package_cover(ui: &mut Ui, cover_rect: Rect, cover: CoverState<'_>) {
    match cover {
        CoverState::Ready(texture) => {
            let uv = cover_uv(texture.resolution_vec2(), MOD_COVER_ASPECT);
            let image = egui::Image::from_texture((texture.id(), texture.resolution_vec2()))
                .fit_to_exact_size(cover_rect.size())
                .uv(uv)
                .corner_radius(CornerRadius::same(12));
            let _ = ui.put(cover_rect, image);
        }
        CoverState::Loading | CoverState::Unavailable => {
            let painter = ui.painter();
            painter.rect_filled(
                cover_rect,
                CornerRadius::same(12),
                Color32::from_rgb(241, 239, 252),
            );
            painter.rect_stroke(
                cover_rect,
                CornerRadius::same(12),
                Stroke::new(1.0, Color32::from_rgb(227, 223, 245)),
                StrokeKind::Inside,
            );
            icons::paint_sparkle(
                painter,
                cover_rect.center() - vec2(0.0, 6.0),
                15.0,
                Color32::from_rgb(150, 142, 224),
            );
            painter.text(
                pos2(cover_rect.center().x, cover_rect.center().y + 25.0),
                egui::Align2::CENTER_CENTER,
                if matches!(cover, CoverState::Loading) {
                    "封面加载中"
                } else {
                    "暂无封面"
                },
                theme::regular(11.0),
                theme::TEXT_MUTED,
            );
        }
    }
}

fn clamped_text(ui: &mut Ui, text: &str, font: egui::FontId, color: Color32, max_rows: usize) {
    if text.is_empty() {
        return;
    }
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::text::TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: ui.available_width(),
        max_rows,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    let galley = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, color);
}

#[derive(Clone, Copy)]
enum ModIconKind {
    Folder,
    Remove,
}

struct ModIconButton {
    kind: ModIconKind,
    id: Id,
}

impl ModIconButton {
    fn folder(id: Id) -> Self {
        Self {
            kind: ModIconKind::Folder,
            id,
        }
    }

    fn remove(id: Id) -> Self {
        Self {
            kind: ModIconKind::Remove,
            id,
        }
    }
}

impl egui::Widget for ModIconButton {
    fn ui(self, ui: &mut Ui) -> egui::Response {
        let (rect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
        let response = ui.interact(rect, self.id, Sense::click());
        let hover =
            ui.ctx()
                .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.10);
        let background = if response.is_pointer_button_down_on() {
            Color32::from_rgb(226, 221, 248)
        } else {
            theme::mix(
                Color32::from_rgba_unmultiplied(255, 255, 255, 242),
                Color32::from_rgb(240, 238, 255),
                hover,
            )
        };
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(10), background);
        painter.rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, Color32::from_rgb(221, 216, 240)),
            StrokeKind::Inside,
        );
        let center = rect.center();
        let color = match self.kind {
            ModIconKind::Folder => theme::ACCENT,
            ModIconKind::Remove => Color32::from_rgb(208, 92, 102),
        };
        let stroke = Stroke::new(1.8, color);
        match self.kind {
            ModIconKind::Folder => {
                let body = Rect::from_min_max(center + vec2(-8.0, -4.0), center + vec2(8.0, 6.5));
                painter.rect_filled(
                    body,
                    CornerRadius::same(2),
                    Color32::from_rgb(240, 238, 255),
                );
                let outline = vec![
                    center + vec2(-8.0, -5.5),
                    center + vec2(-3.5, -5.5),
                    center + vec2(-1.5, -4.0),
                    center + vec2(8.0, -4.0),
                    center + vec2(8.0, 6.5),
                    center + vec2(-8.0, 6.5),
                ];
                painter.add(egui::Shape::closed_line(outline, stroke));
            }
            ModIconKind::Remove => {
                painter.line_segment(
                    [center + vec2(-7.0, -5.0), center + vec2(7.0, -5.0)],
                    stroke,
                );
                painter.line_segment(
                    [center + vec2(-2.5, -7.0), center + vec2(2.5, -7.0)],
                    stroke,
                );
                let body = Rect::from_min_max(center + vec2(-5.0, -2.5), center + vec2(5.0, 7.0));
                painter.rect_stroke(body, CornerRadius::same(2), stroke, StrokeKind::Middle);
                painter.line_segment([center + vec2(-1.8, 0.0), center + vec2(-1.8, 4.5)], stroke);
                painter.line_segment([center + vec2(1.8, 0.0), center + vec2(1.8, 4.5)], stroke);
            }
        }
        let tooltip = match self.kind {
            ModIconKind::Folder => "打开模组文件夹\n可手动修改 config.json 等文件",
            ModIconKind::Remove => "从模组库移除\n只删除库中文件，保留 Downloads 压缩包",
        };
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tooltip)
    }
}

struct PillSwitch {
    on: bool,
    id: Id,
}

impl PillSwitch {
    fn new(on: bool, id: Id) -> Self {
        Self { on, id }
    }
}

impl egui::Widget for PillSwitch {
    fn ui(self, ui: &mut Ui) -> egui::Response {
        let (rect, _) = ui.allocate_exact_size(vec2(52.0, 28.0), Sense::hover());
        let response = ui.interact(rect, self.id, Sense::click());
        let progress = ui
            .ctx()
            .animate_bool_with_time(response.id.with("pill"), self.on, 0.12);
        let track = theme::mix(Color32::from_rgb(203, 207, 220), theme::ACCENT, progress);
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(14), track);
        let knob_x = rect.left() + 14.0 + (rect.width() - 28.0) * progress;
        let knob_center = pos2(knob_x, rect.center().y);
        painter.circle_filled(
            knob_center + vec2(0.0, 1.0),
            10.0,
            Color32::from_rgba_unmultiplied(24, 26, 48, 36),
        );
        painter.circle_filled(knob_center, 10.0, Color32::WHITE);
        let tooltip = if self.on {
            "点击关闭模组"
        } else {
            "点击打开模组"
        };
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tooltip)
    }
}

fn candidates_section(
    ui: &mut Ui,
    candidates: &[PendingArchive],
    compact: bool,
    action: &mut ModAction,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("待导入的下载")
                .font(theme::bold(18.0))
                .color(theme::TEXT_PRIMARY),
        );
        ui.label(
            RichText::new(format!("共 {} 个", candidates.len()))
                .font(theme::regular(12.5))
                .color(theme::TEXT_SECONDARY),
        );
        if !candidates.is_empty() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if small_button(ui, Id::unique("mods_import_all"), "导入全部", true) {
                    *action = ModAction::ImportAll;
                }
            });
        }
    });
    ui.add_space(10.0);
    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if candidates.is_empty() {
            ui.add(
                Label::new(
                    RichText::new("下载文件夹中没有待导入的模组压缩包。")
                        .font(theme::regular(13.0))
                        .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
            return;
        }
        ui.add(
            Label::new(
                RichText::new(
                    "导入只会把压缩包解压到模组库，不会修改游戏 Mods。导入后到“管理”页打开卡片上的开关即可。",
                )
                .font(theme::regular(12.5))
                .color(theme::TEXT_SECONDARY),
            )
            .wrap_mode(TextWrapMode::Wrap),
        );
        ui.add_space(10.0);
        for (index, candidate) in candidates.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.add(
                        Label::new(
                            RichText::new(&candidate.file_name)
                                .font(theme::bold(13.5))
                                .color(theme::TEXT_PRIMARY),
                        )
                        .wrap_mode(TextWrapMode::Wrap),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} · 解压到 LMManager\\Mods",
                            format_bytes(candidate.size)
                        ))
                        .font(theme::regular(12.0))
                        .color(theme::TEXT_MUTED),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_button(
                        ui,
                        Id::unique(("mods_import", candidate.file_name.as_str())),
                        "导入",
                        true,
                    ) {
                        *action = ModAction::Import(candidate.path.clone());
                    }
                });
            });
            if index + 1 < candidates.len() {
                ui.add_space(9.0);
            }
        }
    });
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.1} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        sync::atomic::{AtomicU64, Ordering},
    };

    use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput};

    use super::*;

    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos());
            let path = std::env::temp_dir().join(format!(
                "lmm-mod-test-{}-{label}-{nanos}-{}",
                std::process::id(),
                NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn manifest(name: &str, unique_id: &str, version: &str) -> String {
        format!(
            r#"{{
                "Name": "{name}",
                "Author": "Test Author",
                "Version": "{version}",
                "UniqueID": "{unique_id}",
                "EntryDll": "Mod.dll"
            }}"#
        )
    }

    fn write_archive(path: &Path, entries: &[(&str, &str)]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create archive parent");
        }
        let file = File::create(path).expect("create test archive");
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, content) in entries {
            writer
                .start_file(*name, options)
                .expect("write archive entry");
            writer
                .write_all(content.as_bytes())
                .expect("write entry data");
        }
        writer.finish().expect("finish archive");
    }

    fn write_demo_archive(path: &Path, folder: &str, name: &str, unique_id: &str) {
        let manifest = manifest(name, unique_id, "1.0.0");
        let manifest_path = format!("{folder}/manifest.json");
        let dll_path = format!("{folder}/Mod.dll");
        write_archive(
            path,
            &[
                (manifest_path.as_str(), manifest.as_str()),
                (dll_path.as_str(), "fake dll"),
            ],
        );
    }

    fn demo_library(label: &str) -> (TempDir, PathBuf, PathBuf, ModLibrary) {
        let temp = TempDir::new(label);
        let manager = temp.0.join("LMManager");
        let downloads = manager.join("Downloads");
        fs::create_dir_all(&downloads).expect("create downloads");
        let archive = downloads.join("Demo Mod-1.zip");
        write_demo_archive(&archive, "DemoMod", "Demo Mod", "Example.DemoMod");
        let library = ModLibrary::load(&manager).expect("load library");
        (temp, manager, archive, library)
    }

    fn two_package_library(label: &str) -> (TempDir, PathBuf) {
        let (temp, manager, archive, mut library) = demo_library(label);
        library.import_archive(&archive).expect("import first mod");
        let second = manager.join("Downloads").join("Second Mod-2.zip");
        write_demo_archive(&second, "SecondMod", "Second Mod", "Example.SecondMod");
        library.import_archive(&second).expect("import second mod");
        (temp, manager)
    }

    fn fake_game(temp: &TempDir) -> PathBuf {
        let game = temp.0.join("game");
        fs::create_dir_all(&game).expect("create fake game");
        game
    }

    fn update_candidate(
        package_id: u64,
        package_name: &str,
        installed_version: &str,
        nexus_mod_id: u64,
    ) -> ModUpdateCandidate {
        ModUpdateCandidate {
            package_id,
            package_name: package_name.to_owned(),
            installed_version: installed_version.to_owned(),
            nexus_mod_id,
        }
    }

    fn run_mods_frame(
        ctx: &egui::Context,
        manager: &mut ModManager,
        game_dir: &Path,
    ) -> Vec<String> {
        run_mods_frame_events(ctx, manager, game_dir, Vec::new(), 0.0)
    }

    fn run_mods_frame_events(
        ctx: &egui::Context,
        manager: &mut ModManager,
        game_dir: &Path,
        events: Vec<Event>,
        time: f64,
    ) -> Vec<String> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 1200.0))),
            events,
            time: Some(time),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(theme::CONTENT_BG))
                .show(ui, |ui| {
                    manager.show(ui, ui.max_rect(), game_dir, None);
                });
        });
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    fn pointer_button(position: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: position,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn click_mods_at(
        ctx: &egui::Context,
        manager: &mut ModManager,
        game_dir: &Path,
        target: Pos2,
        time: f64,
    ) {
        run_mods_frame_events(
            ctx,
            manager,
            game_dir,
            vec![Event::PointerMoved(target)],
            time,
        );
        run_mods_frame_events(
            ctx,
            manager,
            game_dir,
            vec![pointer_button(target, true)],
            time + 0.05,
        );
        run_mods_frame_events(
            ctx,
            manager,
            game_dir,
            vec![pointer_button(target, false)],
            time + 0.10,
        );
        run_mods_frame_events(ctx, manager, game_dir, Vec::new(), time + 0.25);
    }

    fn collect_texts(shape: &egui::Shape, texts: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => texts.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_texts(shape, texts);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn smapi_manifest_comments_and_trailing_commas_are_supported() {
        let text = r#"
            {
                /* the generated mod manifest may contain comments */
                "Name": "Demo Mod", // display name
                "Author": "Test Author",
                "Version": "1.2.3",
                "UniqueID": "Example.DemoMod",
                "UpdateKeys": ["Nexus:1234",],
                "Description": "Braces { and } inside a string, and commas, stay intact",
            }
        "#;
        let manifest: SmapiManifest =
            serde_json::from_str(&strip_jsonc(text)).expect("parse relaxed manifest");
        assert_eq!(manifest.name, "Demo Mod");
        assert_eq!(manifest.unique_id, "Example.DemoMod");
        assert_eq!(manifest.version, "1.2.3");
        assert_eq!(manifest.update_keys, ["Nexus:1234"]);
        assert_eq!(
            nexus_mod_id_from_update_keys(&manifest.update_keys),
            Some(1234)
        );
    }

    #[test]
    fn required_dependencies_include_framework_and_skip_optional() {
        let manifest: SmapiManifest = serde_json::from_str(
            r#"{
                "Name": "Dependent Mod",
                "UniqueID": "Example.Dependent",
                "Version": "1.0.0",
                "Dependencies": [
                    {"UniqueID": "Example.Required"},
                    {"UniqueID": "Example.Optional", "IsRequired": false},
                    {"UniqueID": "Example.Explicit", "IsRequired": true},
                    {"UniqueID": "Example.Required"}
                ],
                "ContentPackFor": {"UniqueID": "Pathoschild.ContentPatcher"}
            }"#,
        )
        .expect("parse manifest dependencies");
        assert_eq!(
            required_dependency_ids(&manifest),
            [
                "Example.Required",
                "Example.Explicit",
                "Pathoschild.ContentPatcher"
            ]
        );
    }

    #[test]
    fn enable_disable_preserves_generated_config_in_the_library() {
        let (temp, manager, archive, mut library) = demo_library("config-lifecycle");
        assert_eq!(library.pending_archives().expect("scan downloads").len(), 1);
        let outcome = library.import_archive(&archive).expect("import archive");
        assert_eq!(outcome.name, "Demo Mod");
        assert!(!outcome.updated);
        assert!(
            library
                .pending_archives()
                .expect("rescan downloads")
                .is_empty()
        );
        let package = &library.store.packages[0];
        assert!(!package.enabled);
        assert_eq!(package.components.len(), 1);
        assert_eq!(package.components[0].relative_dir, "DemoMod");
        assert_eq!(package.components[0].unique_id, "Example.DemoMod");
        assert_eq!(
            package_library_directory(&library, 1),
            Some(manager.join("Mods").join("1").join("DemoMod"))
        );

        let game = fake_game(&temp);
        library.enable_package(1, &game).expect("enable package");
        let link = game.join("Mods").join("DemoMod");
        assert!(
            is_directory_link(&link),
            "game entry must be a directory link"
        );
        assert_eq!(
            fs::read_to_string(link.join("Mod.dll")).expect("read linked DLL placeholder"),
            "fake dll"
        );

        let generated = link.join("config.json");
        fs::write(&generated, br#"{"Volume":0.7}"#).expect("write generated config through link");
        let stored_config = manager
            .join("Mods")
            .join("1")
            .join("DemoMod")
            .join("config.json");
        assert_eq!(
            fs::read_to_string(&stored_config).expect("config recorded in library"),
            r#"{"Volume":0.7}"#
        );

        library.disable_package(1, &game).expect("disable package");
        assert!(!is_directory_link(&link));
        assert!(!link.exists(), "deployment link must be gone");
        assert!(
            stored_config.is_file(),
            "disabling must not delete runtime configuration"
        );
        assert!(
            stored_config.with_file_name("Mod.dll").is_file(),
            "disabling must not delete mod files"
        );

        library.enable_package(1, &game).expect("re-enable package");
        assert_eq!(
            fs::read_to_string(link.join("config.json")).expect("config after re-enable"),
            r#"{"Volume":0.7}"#
        );
        library.disable_package(1, &game).expect("disable again");

        let reloaded = ModLibrary::load(&manager).expect("reload library");
        assert_eq!(reloaded.store.packages.len(), 1);
        assert!(!reloaded.store.packages[0].enabled);
    }

    #[test]
    fn existing_real_folder_is_never_overwritten_or_deleted() {
        let (temp, _manager, archive, mut library) = demo_library("collision");
        library.import_archive(&archive).expect("import archive");
        let game = fake_game(&temp);
        let existing = game.join("Mods").join("DemoMod");
        fs::create_dir_all(&existing).expect("create existing folder");
        fs::write(existing.join("keep.txt"), b"manual install").expect("write marker");

        let error = library
            .enable_package(1, &game)
            .expect_err("collision must fail");
        assert!(error.contains("已存在"));
        assert_eq!(
            fs::read_to_string(existing.join("keep.txt")).expect("existing file intact"),
            "manual install"
        );
        assert!(!is_directory_link(&existing));
        assert!(!library.store.packages[0].enabled);
    }

    #[test]
    fn update_import_replaces_package_and_preserves_config_switch_and_translations() {
        let temp = TempDir::new("update-import");
        let manager = temp.0.join("LMManager");
        let downloads = manager.join("Downloads");
        fs::create_dir_all(&downloads).expect("create downloads");
        let old_manifest = manifest("Demo Mod", "Example.DemoMod", "1.0.0");
        let old_archive = downloads.join("Demo Mod-1.0.0.zip");
        write_archive(
            &old_archive,
            &[
                ("DemoMod/manifest.json", old_manifest.as_str()),
                ("DemoMod/Mod.dll", "old dll"),
                ("DemoMod/config.json", r#"{"shipped":"old"}"#),
                ("DemoMod/i18n/default.json", r#"{"old":true}"#),
                ("DemoMod/i18n/zh.json", r#"{"official":"old"}"#),
                ("DemoMod/obsolete.txt", "remove me"),
            ],
        );
        let mut library = ModLibrary::load(&manager).expect("load library");
        let outcome = library.import_archive(&old_archive).expect("import old");
        assert!(!outcome.updated);
        let component_dir = manager.join("Mods").join("1").join("DemoMod");
        fs::write(
            component_dir.join("config.json"),
            r#"{"keep":true,"volume":0.7}"#,
        )
        .expect("seed config");
        fs::write(
            component_dir.join("i18n").join("zh.json"),
            r#"{"generated":"保留"}"#,
        )
        .expect("seed translation");
        fs::create_dir_all(component_dir.join("i18n").join("zh")).expect("create zh dir");
        fs::write(
            component_dir.join("i18n").join("zh").join("extra.json"),
            r#"{"kept":true}"#,
        )
        .expect("seed language directory translation");
        let game = fake_game(&temp);
        library
            .enable_package(1, &game)
            .expect("enable old package");
        let link = game.join("Mods").join("DemoMod");
        assert!(is_directory_link(&link));

        let new_manifest = manifest("Demo Mod", "Example.DemoMod", "1.1.0");
        let new_archive = downloads.join("Demo Mod-1.1.0.zip");
        write_archive(
            &new_archive,
            &[
                ("DemoMod/manifest.json", new_manifest.as_str()),
                ("DemoMod/Mod.dll", "new dll"),
                ("DemoMod/config.json", r#"{"shipped":"new"}"#),
                ("DemoMod/i18n/default.json", r#"{"new":true}"#),
                ("DemoMod/i18n/zh.json", r#"{"official":"new"}"#),
                ("DemoMod/newfile.txt", "new file"),
            ],
        );

        let outcome = library
            .import_archive(&new_archive)
            .expect("update existing package");
        assert!(outcome.updated);
        assert_eq!(outcome.name, "Demo Mod");
        assert_eq!(outcome.version, "1.1.0");
        assert!(outcome.warning.is_none());
        assert_eq!(library.store.packages.len(), 1);
        let package = &library.store.packages[0];
        assert_eq!(package.id, 1);
        assert_eq!(package.version, "1.1.0");
        assert!(package.enabled);
        assert_eq!(package.source_archive, "Demo Mod-1.1.0.zip");
        assert_eq!(package.previous_source_archives, ["Demo Mod-1.0.0.zip"]);
        assert_eq!(package.components[0].relative_dir, "DemoMod");
        assert_eq!(package.components[0].link_name.as_deref(), Some("DemoMod"));
        assert!(package.deployed_mods_dir.is_some());

        assert_eq!(
            fs::read_to_string(component_dir.join("Mod.dll")).expect("new dll"),
            "new dll"
        );
        assert_eq!(
            fs::read_to_string(component_dir.join("config.json")).expect("preserved config"),
            r#"{"keep":true,"volume":0.7}"#
        );
        assert_eq!(
            fs::read_to_string(component_dir.join("i18n").join("zh.json"))
                .expect("preserved generated translation"),
            r#"{"generated":"保留"}"#
        );
        assert_eq!(
            fs::read_to_string(component_dir.join("i18n").join("zh").join("extra.json"))
                .expect("preserved translation directory"),
            r#"{"kept":true}"#
        );
        assert_eq!(
            fs::read_to_string(component_dir.join("i18n").join("default.json"))
                .expect("new default translation"),
            r#"{"new":true}"#
        );
        assert_eq!(
            fs::read_to_string(component_dir.join("newfile.txt")).expect("new file"),
            "new file"
        );
        assert!(!component_dir.join("obsolete.txt").exists());

        assert!(is_directory_link(&link));
        assert_eq!(
            fs::read_to_string(link.join("Mod.dll")).expect("linked new dll"),
            "new dll"
        );
        assert_eq!(
            fs::read_to_string(link.join("config.json")).expect("linked config"),
            r#"{"keep":true,"volume":0.7}"#
        );
        assert!(
            library
                .pending_archives()
                .expect("scan downloads")
                .is_empty()
        );
        let duplicate = library
            .import_archive(&old_archive)
            .expect_err("old archive remains marked as imported");
        assert!(duplicate.contains("已经导入模组库"));
        let directories: Vec<String> = fs::read_dir(manager.join("Mods"))
            .expect("read library")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(directories, ["1"]);
    }

    #[test]
    fn update_import_rejects_older_and_same_versions_without_changes() {
        let temp = TempDir::new("update-version-guard");
        let manager = temp.0.join("LMManager");
        let downloads = manager.join("Downloads");
        fs::create_dir_all(&downloads).expect("create downloads");
        let current_manifest = manifest("Demo Mod", "Example.DemoMod", "2.0.0");
        let current_archive = downloads.join("Demo Mod-2.0.0.zip");
        write_archive(
            &current_archive,
            &[
                ("DemoMod/manifest.json", current_manifest.as_str()),
                ("DemoMod/Mod.dll", "current dll"),
            ],
        );
        let mut library = ModLibrary::load(&manager).expect("load library");
        library
            .import_archive(&current_archive)
            .expect("import current version");
        let component_dir = manager.join("Mods").join("1").join("DemoMod");
        fs::write(component_dir.join("config.json"), r#"{"keep":true}"#).expect("seed config");

        let older_manifest = manifest("Demo Mod", "Example.DemoMod", "1.0.0");
        let older_archive = downloads.join("Demo Mod-1.0.0.zip");
        write_archive(
            &older_archive,
            &[
                ("DemoMod/manifest.json", older_manifest.as_str()),
                ("DemoMod/Mod.dll", "older dll"),
            ],
        );
        let error = library
            .import_archive(&older_archive)
            .expect_err("downgrade must be rejected");
        assert!(error.contains("低于已安装版本"));

        let same_manifest = manifest("Demo Mod", "Example.DemoMod", "2.0.0");
        let same_archive = downloads.join("Demo Mod-2.0.0-repack.zip");
        write_archive(
            &same_archive,
            &[
                ("DemoMod/manifest.json", same_manifest.as_str()),
                ("DemoMod/Mod.dll", "same version dll"),
            ],
        );
        let error = library
            .import_archive(&same_archive)
            .expect_err("same version must not silently replace");
        assert!(error.contains("相同版本"));
        assert_eq!(library.store.packages.len(), 1);
        assert_eq!(library.store.packages[0].version, "2.0.0");
        assert_eq!(
            fs::read_to_string(component_dir.join("Mod.dll")).expect("current dll"),
            "current dll"
        );
        assert_eq!(
            fs::read_to_string(component_dir.join("config.json")).expect("config"),
            r#"{"keep":true}"#
        );
        let directories: Vec<String> = fs::read_dir(manager.join("Mods"))
            .expect("read library")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(directories, ["1"]);
    }

    #[test]
    fn update_import_rejects_partial_overlap_and_handles_layout_changes() {
        let temp = TempDir::new("update-structure");
        let manager = temp.0.join("LMManager");
        let downloads = manager.join("Downloads");
        fs::create_dir_all(&downloads).expect("create downloads");
        let old_manifest = manifest("Demo Mod", "Example.DemoMod", "1.0.0");
        let old_archive = downloads.join("Demo Mod-1.0.0.zip");
        write_archive(
            &old_archive,
            &[
                ("DemoMod/manifest.json", old_manifest.as_str()),
                ("DemoMod/Mod.dll", "old dll"),
            ],
        );
        let mut library = ModLibrary::load(&manager).expect("load library");
        library
            .import_archive(&old_archive)
            .expect("import old version");
        let old_config = manager
            .join("Mods")
            .join("1")
            .join("DemoMod")
            .join("config.json");
        fs::write(&old_config, r#"{"keep":true}"#).expect("seed config");
        let game = fake_game(&temp);
        library
            .enable_package(1, &game)
            .expect("enable old package");

        let partial_manifest = manifest("Demo Mod", "Example.DemoMod", "1.1.0");
        let extra_manifest = manifest("Extra Mod", "Example.Extra", "1.0.0");
        let partial_archive = downloads.join("Demo Mod-partial.zip");
        write_archive(
            &partial_archive,
            &[
                ("DemoMod/manifest.json", partial_manifest.as_str()),
                ("Extra/manifest.json", extra_manifest.as_str()),
            ],
        );
        let error = library
            .import_archive(&partial_archive)
            .expect_err("partial component overlap must be rejected");
        assert!(error.contains("只有部分 UniqueID 相同"));
        assert_eq!(library.store.packages[0].version, "1.0.0");

        let moved_manifest = manifest("Demo Mod", "Example.DemoMod", "1.1.0");
        let moved_archive = downloads.join("Demo Mod-moved.zip");
        write_archive(
            &moved_archive,
            &[
                ("DemoModMoved/manifest.json", moved_manifest.as_str()),
                ("DemoModMoved/Mod.dll", "moved dll"),
            ],
        );
        let error = library
            .import_archive(&moved_archive)
            .expect_err("enabled layout change must be rejected");
        assert!(error.contains("更改了组件目录结构"));
        assert!(library.store.packages[0].enabled);
        assert_eq!(
            fs::read_to_string(old_config).expect("old config intact"),
            r#"{"keep":true}"#
        );

        library
            .disable_package(1, &game)
            .expect("disable before layout-changing update");
        let outcome = library
            .import_archive(&moved_archive)
            .expect("disabled package may change layout");
        assert!(outcome.updated);
        assert_eq!(outcome.version, "1.1.0");
        let package = &library.store.packages[0];
        assert!(!package.enabled);
        assert_eq!(package.components[0].relative_dir, "DemoModMoved");
        let new_config = manager
            .join("Mods")
            .join("1")
            .join("DemoModMoved")
            .join("config.json");
        assert_eq!(
            fs::read_to_string(new_config).expect("config moved with component"),
            r#"{"keep":true}"#
        );
        assert!(!game.join("Mods").join("DemoMod").exists());
        library
            .enable_package(1, &game)
            .expect("re-enable moved update");
        let link = game.join("Mods").join("DemoMod");
        assert!(is_directory_link(&link));
        assert_eq!(
            fs::read_to_string(link.join("Mod.dll")).expect("linked moved dll"),
            "moved dll"
        );
    }

    #[test]
    fn enabling_checks_dependencies_installed_and_enabled_through_the_chain() {
        let temp = TempDir::new("dependency-check");
        let manager = temp.0.join("LMManager");
        let downloads = manager.join("Downloads");
        fs::create_dir_all(&downloads).expect("create downloads");
        let core_manifest = manifest("Core Mod", "Example.Core", "1.0.0");
        let middle_manifest = r#"{
            "Name": "Middle Mod",
            "Author": "Test Author",
            "Version": "1.0.0",
            "UniqueID": "Example.Middle",
            "EntryDll": "Middle.dll",
            "Dependencies": [{"UniqueID": "Example.Core"}]
        }"#;
        let top_manifest = r#"{
            "Name": "Top Mod",
            "Author": "Test Author",
            "Version": "1.0.0",
            "UniqueID": "Example.Top",
            "EntryDll": "Top.dll",
            "Dependencies": [
                {"UniqueID": "Example.Middle", "IsRequired": true},
                {"UniqueID": "Example.NotInstalledOptional", "IsRequired": false}
            ]
        }"#;
        write_archive(
            &downloads.join("Core.zip"),
            &[("Core/manifest.json", &core_manifest)],
        );
        write_archive(
            &downloads.join("Middle.zip"),
            &[("Middle/manifest.json", middle_manifest)],
        );
        write_archive(
            &downloads.join("Top.zip"),
            &[("Top/manifest.json", top_manifest)],
        );
        let mut library = ModLibrary::load(&manager).expect("load library");
        for archive in ["Core.zip", "Middle.zip", "Top.zip"] {
            library
                .import_archive(&downloads.join(archive))
                .expect("import dependency test archive");
        }
        let game = fake_game(&temp);

        let error = library
            .enable_package(2, &game)
            .expect_err("middle requires core to be enabled");
        assert!(error.contains("前置模组检查未通过"));
        assert!(error.contains("Core Mod（Example.Core）"));
        assert!(error.contains("开关未打开"));
        assert!(!game.join("Mods").join("Middle").exists());
        assert!(!library.store.packages[1].enabled);

        let error = library
            .enable_package(3, &game)
            .expect_err("top requires middle");
        assert!(error.contains("Middle Mod（Example.Middle）"));

        library.enable_package(1, &game).expect("enable core");
        library.enable_package(2, &game).expect("enable middle");
        library.disable_package(1, &game).expect("disable core");
        let error = library
            .enable_package(3, &game)
            .expect_err("enabled middle still needs the disabled core");
        assert!(error.contains("Core Mod（Example.Core）"));

        library.enable_package(1, &game).expect("re-enable core");
        library
            .enable_package(3, &game)
            .expect("optional missing dependency must not block top");
        assert!(library.store.packages[2].enabled);
    }

    #[test]
    fn bulk_enable_handles_dependency_order_and_bulk_disable_preserves_files() {
        let temp = TempDir::new("bulk-toggle");
        let manager = temp.0.join("LMManager");
        let downloads = manager.join("Downloads");
        fs::create_dir_all(&downloads).expect("create downloads");
        let core_manifest = manifest("Bulk Core", "Example.BulkCore", "1.0.0");
        let middle_manifest = r#"{
            "Name": "Bulk Middle",
            "Author": "Test Author",
            "Version": "1.0.0",
            "UniqueID": "Example.BulkMiddle",
            "EntryDll": "Middle.dll",
            "Dependencies": [{"UniqueID": "Example.BulkCore"}]
        }"#;
        let top_manifest = r#"{
            "Name": "Bulk Top",
            "Author": "Test Author",
            "Version": "1.0.0",
            "UniqueID": "Example.BulkTop",
            "EntryDll": "Top.dll",
            "Dependencies": [{"UniqueID": "Example.BulkMiddle"}]
        }"#;
        let orphan_manifest = r#"{
            "Name": "Bulk Orphan",
            "Author": "Test Author",
            "Version": "1.0.0",
            "UniqueID": "Example.BulkOrphan",
            "EntryDll": "Orphan.dll",
            "Dependencies": [{"UniqueID": "Example.BulkMissing"}]
        }"#;
        write_archive(
            &downloads.join("00-Orphan.zip"),
            &[("Orphan/manifest.json", orphan_manifest)],
        );
        write_archive(
            &downloads.join("01-Top.zip"),
            &[("Top/manifest.json", top_manifest)],
        );
        write_archive(
            &downloads.join("02-Middle.zip"),
            &[("Middle/manifest.json", middle_manifest)],
        );
        write_archive(
            &downloads.join("03-Core.zip"),
            &[("Core/manifest.json", &core_manifest)],
        );
        let mut library = ModLibrary::load(&manager).expect("load library");
        for archive in [
            "00-Orphan.zip",
            "01-Top.zip",
            "02-Middle.zip",
            "03-Core.zip",
        ] {
            library
                .import_archive(&downloads.join(archive))
                .expect("import bulk test archive");
        }
        let game = fake_game(&temp);
        let result = library.enable_all_packages(&game);
        assert_eq!(result.changed, 3);
        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].0, "Bulk Orphan");
        assert!(result.failures[0].1.contains("Example.BulkMissing"));
        for name in ["Bulk Core", "Bulk Middle", "Bulk Top"] {
            assert!(
                library
                    .store
                    .packages
                    .iter()
                    .find(|package| package.name == name)
                    .is_some_and(|package| package.enabled),
                "{name} should be enabled"
            );
        }
        assert!(
            library
                .store
                .packages
                .iter()
                .find(|package| package.name == "Bulk Orphan")
                .is_some_and(|package| !package.enabled)
        );
        for link in ["Top", "Middle", "Core"] {
            assert!(
                is_directory_link(&game.join("Mods").join(link)),
                "{link} link should exist"
            );
        }
        let config = manager
            .join("Mods")
            .join("4")
            .join("Core")
            .join("config.json");
        fs::write(&config, "{\"keep\":true}").expect("write generated config");

        let result = library.disable_all_packages(&game);
        assert_eq!(result.changed, 3);
        assert!(result.failures.is_empty());
        assert!(
            library
                .store
                .packages
                .iter()
                .all(|package| !package.enabled)
        );
        for link in ["Top", "Middle", "Core"] {
            assert!(!game.join("Mods").join(link).exists());
        }
        assert!(config.is_file(), "bulk disable must keep library files");
        let again = library.disable_all_packages(&game);
        assert_eq!(again.changed, 0);
        assert!(again.failures.is_empty());
    }

    #[test]
    fn enabling_reports_required_dependency_missing_from_the_library() {
        let temp = TempDir::new("missing-dependency");
        let manager = temp.0.join("LMManager");
        let downloads = manager.join("Downloads");
        fs::create_dir_all(&downloads).expect("create downloads");
        let dependent_manifest = r#"{
            "Name": "Needs Missing Mod",
            "Author": "Test Author",
            "Version": "1.0.0",
            "UniqueID": "Example.NeedsMissing",
            "EntryDll": "NeedsMissing.dll",
            "Dependencies": [{"UniqueID": "Example.NotInstalled"}]
        }"#;
        write_archive(
            &downloads.join("Dependent.zip"),
            &[("Dependent/manifest.json", dependent_manifest)],
        );
        let mut library = ModLibrary::load(&manager).expect("load library");
        library
            .import_archive(&downloads.join("Dependent.zip"))
            .expect("import dependent");
        let game = fake_game(&temp);
        let error = library
            .enable_package(1, &game)
            .expect_err("missing prerequisite must block enabling");
        assert!(error.contains("未安装或未导入"));
        assert!(error.contains("Example.NotInstalled"));
        assert!(!library.store.packages[0].enabled);
        assert!(!game.join("Mods").join("Dependent").exists());
    }

    #[test]
    fn package_must_be_disabled_before_removal_and_download_is_kept() {
        let (temp, manager, archive, mut library) = demo_library("remove");
        library.import_archive(&archive).expect("import archive");
        let game = fake_game(&temp);
        library.enable_package(1, &game).expect("enable package");
        let error = library
            .remove_package(1)
            .expect_err("enabled package cannot be removed");
        assert!(error.contains("先关闭"));
        library.disable_package(1, &game).expect("disable package");
        library.remove_package(1).expect("remove package");
        assert!(!manager.join("Mods").join("1").exists());
        assert!(archive.is_file(), "source download must remain");
        assert!(library.pending_archives().expect("rescan").len() == 1);
        let reloaded = ModLibrary::load(&manager).expect("reload library");
        assert!(reloaded.store.packages.is_empty());
    }

    #[test]
    fn nested_manifests_belong_to_their_parent_and_sibling_mods_are_separate() {
        let temp = TempDir::new("component-discovery");
        let archive = temp.0.join("bundle.zip");
        let root_manifest = manifest("Root Mod", "Example.Root", "1.0.0");
        let nested_manifest = manifest("Nested Component", "Example.Nested", "1.0.0");
        let sibling_manifest = manifest("Sibling Mod", "Example.Sibling", "1.0.0");
        write_archive(
            &archive,
            &[
                ("Root/manifest.json", &root_manifest),
                ("Root/Nested/manifest.json", &nested_manifest),
                ("Sibling/manifest.json", &sibling_manifest),
            ],
        );
        let manager = temp.0.join("LMManager");
        fs::create_dir_all(manager.join("Downloads")).expect("create downloads");
        let mut library = ModLibrary::load(&manager).expect("load library");
        library.import_archive(&archive).expect("import bundle");
        let components = &library.store.packages[0].components;
        let mut relative_dirs: Vec<&str> = components
            .iter()
            .map(|component| component.relative_dir.as_str())
            .collect();
        relative_dirs.sort_unstable();
        assert_eq!(relative_dirs, ["Root", "Sibling"]);
        assert_eq!(
            package_library_directory(&library, 1),
            Some(manager.join("Mods").join("1"))
        );
    }

    #[test]
    fn content_pack_sibling_does_not_replace_the_main_dll_as_package_name() {
        let temp = TempDir::new("main-component");
        let archive = temp.0.join("Better Junimos-style.zip");
        let main_manifest = manifest("Better Junimos", "Example.BetterJunimos", "3.2.0");
        let content_pack_manifest = r#"{
            "Name": "[CP] Better Junimos Config Wizard",
            "Author": "Content Pack Author",
            "Version": "3.2.0",
            "UniqueID": "Example.BetterJunimos.ConfigWizard",
            "ContentPackFor": {"UniqueID": "Pathoschild.ContentPatcher"},
            "UpdateKeys": []
        }"#;
        write_archive(
            &archive,
            &[
                (
                    "BetterJunimos/[CP] Better Junimos Config Wizard/manifest.json",
                    content_pack_manifest,
                ),
                ("BetterJunimos/BetterJunimos/manifest.json", &main_manifest),
            ],
        );
        let framework_archive = temp.0.join("ContentPatcher.zip");
        let framework_manifest = manifest("Content Patcher", "Pathoschild.ContentPatcher", "2.9.1");
        write_archive(
            &framework_archive,
            &[("ContentPatcher/manifest.json", &framework_manifest)],
        );
        let manager = temp.0.join("LMManager");
        fs::create_dir_all(manager.join("Downloads")).expect("create downloads");
        let mut library = ModLibrary::load(&manager).expect("load library");
        library.import_archive(&archive).expect("import bundle");
        library
            .import_archive(&framework_archive)
            .expect("import framework");
        let package = &library.store.packages[0];
        assert_eq!(package.components.len(), 2);
        assert_eq!(
            package.components[0].name, "[CP] Better Junimos Config Wizard",
            "content packs sort before the main folder in this archive"
        );
        assert_eq!(package.components[1].name, "Better Junimos");
        assert_eq!(package.name, "Better Junimos");
        assert_eq!(package.author, "Test Author");

        let game = fake_game(&temp);
        let error = library
            .enable_package(1, &game)
            .expect_err("content pack component requires Content Patcher");
        assert!(error.contains("Pathoschild.ContentPatcher"));
        library
            .enable_package(2, &game)
            .expect("enable Content Patcher");
        library.enable_package(1, &game).expect("enable bundle");
        let game_mods = game.join("Mods");
        assert!(is_directory_link(&game_mods.join("BetterJunimos")));
        assert!(is_directory_link(
            &game_mods.join("[CP] Better Junimos Config Wizard")
        ));
        assert_eq!(
            package_library_directory(&library, 1),
            Some(manager.join("Mods").join("1"))
        );
        library.disable_package(1, &game).expect("disable bundle");
        assert!(!game_mods.join("BetterJunimos").exists());
        assert!(!game_mods.join("[CP] Better Junimos Config Wizard").exists());
    }

    #[test]
    fn localization_scan_finds_root_and_nested_i18n_directories() {
        let temp = TempDir::new("localization-scan");
        let manager_root = temp.0.join("LMManager");
        fs::create_dir_all(manager_root.join("Downloads")).expect("create downloads");
        let archive = manager_root.join("Downloads").join("Demo Mod-1.0.0.zip");
        let manifest = manifest("Demo Mod", "Example.DemoMod", "1.0.0");
        write_archive(
            &archive,
            &[
                ("DemoMod/manifest.json", &manifest),
                ("DemoMod/Mod.dll", "fake dll"),
                ("DemoMod/i18n/default.json", r#"{"root":"Root text"}"#),
                ("DemoMod/i18n/zh.json", r#"{"root":"根文本"}"#),
                (
                    "DemoMod/Sub/i18n/default.json",
                    r#"{"nested":"Nested text"}"#,
                ),
            ],
        );
        let mut manager = ModManager::from_root(manager_root);
        manager.ensure_loaded();
        manager.import_paths(&[archive], false);

        let targets = manager.localization_targets().expect("scan targets");
        assert_eq!(targets.len(), 2);
        assert!(targets.iter().all(|target| target.package_id == 1
            && target.package_name == "Demo Mod"
            && target.component_name == "Demo Mod"
            && target.unique_id == "Example.DemoMod"));
        let mut directories: Vec<String> = targets
            .iter()
            .map(|target| {
                target
                    .i18n_dir
                    .strip_prefix(&temp.0)
                    .expect("target under temp dir")
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        directories.sort();
        assert_eq!(
            directories,
            [
                "LMManager/Mods/1/DemoMod/Sub/i18n",
                "LMManager/Mods/1/DemoMod/i18n",
            ]
        );
    }

    #[test]
    fn unsafe_archive_paths_are_rejected() {
        let temp = TempDir::new("unsafe-archive");
        let archive = temp.0.join("unsafe.zip");
        let manifest_text = manifest("Unsafe Mod", "Example.Unsafe", "1.0.0");
        write_archive(
            &archive,
            &[
                ("Unsafe/manifest.json", &manifest_text),
                ("../outside.txt", "should not escape"),
            ],
        );
        let manager = temp.0.join("LMManager");
        fs::create_dir_all(manager.join("Downloads")).expect("create downloads");
        let mut library = ModLibrary::load(&manager).expect("load library");
        let error = library
            .import_archive(&archive)
            .expect_err("unsafe archive must fail");
        assert!(error.contains("不安全的路径"));
        assert!(!temp.0.join("outside.txt").exists());
        assert!(library.store.packages.is_empty());
    }

    #[test]
    fn library_backup_round_trips_and_reimport_skips_conflicts() {
        let (temp, manager) = two_package_library("backup-roundtrip");
        let config_path = manager
            .join("Mods")
            .join("1")
            .join("DemoMod")
            .join("config.json");
        let config_text = "{\n  \"keep\": true\n}\n";
        fs::write(&config_path, config_text).expect("write generated config");
        fs::create_dir_all(manager.join("Mods").join("1").join("DemoMod").join("empty"))
            .expect("create empty directory");
        let backup = temp.0.join("library-backup.zip");
        let report = export_library_backup(&manager, &backup).expect("export library");
        assert_eq!(report.package_count, 2);
        assert!(report.file_count >= 5);
        assert!(report.bytes > 0);
        assert_eq!(report.path, backup);

        let mut archive = zip::ZipArchive::new(File::open(&backup).unwrap()).unwrap();
        let mut manifest_text = String::new();
        archive
            .by_name(BACKUP_MANIFEST_FILE)
            .expect("backup manifest")
            .read_to_string(&mut manifest_text)
            .expect("read backup manifest");
        let manifest: serde_json::Value =
            serde_json::from_str(&manifest_text).expect("parse backup manifest");
        assert_eq!(manifest["format"], BACKUP_FORMAT);
        assert_eq!(manifest["version"].as_u64(), Some(BACKUP_VERSION as u64));
        assert_eq!(manifest["packages"].as_array().map(Vec::len), Some(2));
        let names: Vec<String> = (0..archive.len())
            .map(|index| {
                archive
                    .by_index(index)
                    .unwrap()
                    .name()
                    .unwrap()
                    .into_owned()
            })
            .collect();
        assert!(
            names
                .iter()
                .any(|name| name == "Mods/1/DemoMod/config.json")
        );
        assert!(
            names
                .iter()
                .any(|name| { name == "Mods/1/DemoMod/empty/" || name == "Mods/1/DemoMod/empty" })
        );
        assert!(!names.iter().any(|name| {
            name.starts_with("Downloads/")
                || name.starts_with("Backups/")
                || name.contains("nexus_api_key")
        }));
        drop(archive);

        let restored = TempDir::new("backup-restored");
        let report = import_library_backup(&restored.0, &backup).expect("import backup");
        assert_eq!((report.total, report.imported, report.skipped), (2, 2, 0));
        assert!(report.conflicts.is_empty());
        let library = ModLibrary::load(&restored.0).expect("load restored library");
        assert_eq!(library.store.packages.len(), 2);
        assert!(library.store.packages.iter().all(|package| {
            !package.enabled
                && package.deployed_mods_dir.is_none()
                && package
                    .components
                    .iter()
                    .all(|component| component.link_name.is_none())
        }));
        assert_eq!(
            fs::read_to_string(
                restored
                    .0
                    .join("Mods")
                    .join("1")
                    .join("DemoMod")
                    .join("config.json")
            )
            .expect("restored config"),
            config_text
        );

        let report = import_library_backup(&restored.0, &backup).expect("re-import backup");
        assert_eq!((report.total, report.imported, report.skipped), (2, 0, 2));
        assert!(
            report
                .conflicts
                .iter()
                .any(|conflict| conflict.name == "Demo Mod"
                    && conflict.reason.contains("Example.DemoMod"))
        );
        let library = ModLibrary::load(&restored.0).expect("reload restored library");
        assert_eq!(library.store.packages.len(), 2);
        assert_eq!(
            fs::read_dir(restored.0.join("Mods"))
                .expect("read restored mods")
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .count(),
            2
        );
        let staging_dirs = fs::read_dir(&restored.0)
            .expect("read restored manager")
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".backup-import-")
            })
            .count();
        assert_eq!(staging_dirs, 0);
    }

    #[test]
    fn backup_import_only_skips_conflicting_packages() {
        let (source_temp, source_root) = two_package_library("backup-conflict-source");
        let backup = source_temp.0.join("library-backup.zip");
        export_library_backup(&source_root, &backup).expect("export source library");

        let destination = TempDir::new("backup-conflict-destination");
        let existing_archive = destination.0.join("Demo Mod-1.zip");
        write_demo_archive(&existing_archive, "DemoMod", "Demo Mod", "Example.DemoMod");
        let mut existing_library = ModLibrary::load(&destination.0).expect("load destination");
        existing_library
            .import_archive(&existing_archive)
            .expect("import existing demo mod");
        let existing_config = destination
            .0
            .join("Mods")
            .join("1")
            .join("DemoMod")
            .join("config.json");
        fs::write(&existing_config, "existing-config").expect("seed existing config");
        drop(existing_library);

        let report =
            import_library_backup(&destination.0, &backup).expect("import backup with conflict");
        assert_eq!((report.total, report.imported, report.skipped), (2, 1, 1));
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.conflicts[0].name, "Demo Mod");
        assert!(report.conflicts[0].reason.contains("Example.DemoMod"));
        let library = ModLibrary::load(&destination.0).expect("reload destination");
        assert_eq!(library.store.packages.len(), 2);
        let existing = library
            .store
            .packages
            .iter()
            .find(|package| package.id == 1)
            .expect("existing package remains");
        assert_eq!(existing.name, "Demo Mod");
        let imported = library
            .store
            .packages
            .iter()
            .find(|package| package.name == "Second Mod")
            .expect("non-conflicting package imported");
        assert_eq!(imported.id, 2);
        assert!(!imported.enabled);
        assert!(
            imported
                .components
                .iter()
                .all(|component| component.link_name.is_none())
        );
        assert_eq!(
            fs::read_to_string(&existing_config).expect("existing config remains"),
            "existing-config"
        );
    }

    #[test]
    fn backup_import_rejects_non_lmm_archives_without_changing_library() {
        let temp = TempDir::new("backup-non-lmm");
        let archive = temp.0.join("ordinary-mod.zip");
        let manifest_text = manifest("Demo Mod", "Example.DemoMod", "1.0.0");
        write_archive(&archive, &[("DemoMod/manifest.json", &manifest_text)]);
        let manager = temp.0.join("LMManager");
        let error =
            import_library_backup(&manager, &archive).expect_err("ordinary archive must fail");
        assert!(error.contains("lmm-library-backup.json") || error.contains("不是 LMM"));
        let library = ModLibrary::load(&manager).expect("library remains readable");
        assert!(library.store.packages.is_empty());
        assert!(
            fs::read_dir(&manager)
                .expect("read manager directory")
                .flatten()
                .all(|entry| !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".backup-import-"))
        );
    }

    #[test]
    fn backup_import_rejects_unsafe_component_paths_and_empty_export_has_no_file() {
        let temp = TempDir::new("backup-unsafe");
        let archive = temp.0.join("unsafe-backup.zip");
        let metadata = serde_json::json!({
            "format": BACKUP_FORMAT,
            "version": BACKUP_VERSION,
            "packages": [{
                "id": 1,
                "name": "Bad Mod",
                "components": [{
                    "relative_dir": "../outside",
                    "name": "Bad Mod",
                    "version": "1.0.0",
                    "author": "Tester",
                    "unique_id": "Example.Bad"
                }]
            }]
        })
        .to_string();
        let manifest_text = manifest("Bad Mod", "Example.Bad", "1.0.0");
        write_archive(
            &archive,
            &[
                (BACKUP_MANIFEST_FILE, &metadata),
                ("Mods/1/manifest.json", &manifest_text),
            ],
        );
        let manager = temp.0.join("LMManager");
        let error =
            import_library_backup(&manager, &archive).expect_err("unsafe path must be rejected");
        assert!(error.contains("不安全的组件目录"));
        assert!(
            ModLibrary::load(&manager)
                .expect("library remains readable")
                .store
                .packages
                .is_empty()
        );

        let empty_manager = temp.0.join("empty-LMManager");
        fs::create_dir_all(&empty_manager).expect("create empty manager");
        let destination = temp.0.join("empty-backup.zip");
        let error = export_library_backup(&empty_manager, &destination)
            .expect_err("empty library cannot export");
        assert!(error.contains("模组库为空"));
        assert!(!destination.exists());
    }

    #[test]
    fn backup_export_only_includes_selected_packages() {
        let (temp, manager) = two_package_library("backup-selected");
        let selected = HashSet::from([2u64]);
        let backup = temp.0.join("selected-backup.zip");
        let report = export_library_backup_selected(&manager, &backup, &selected)
            .expect("export selected library");
        assert_eq!(report.package_count, 1);
        assert_eq!(report.path, backup);

        let mut archive = zip::ZipArchive::new(File::open(&backup).unwrap()).unwrap();
        let mut manifest_text = String::new();
        archive
            .by_name(BACKUP_MANIFEST_FILE)
            .expect("backup manifest")
            .read_to_string(&mut manifest_text)
            .expect("read backup manifest");
        let manifest: serde_json::Value =
            serde_json::from_str(&manifest_text).expect("parse backup manifest");
        let packages = manifest["packages"].as_array().expect("manifest packages");
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0]["name"], "Second Mod");
        for index in 0..archive.len() {
            let name = archive
                .by_index(index)
                .expect("open backup entry")
                .name()
                .expect("entry name")
                .into_owned();
            assert!(
                name == BACKUP_MANIFEST_FILE || name.starts_with("Mods/2/"),
                "unexpected entry: {name}"
            );
        }
        drop(archive);

        let destination = TempDir::new("backup-selected-destination");
        let report =
            import_library_backup(&destination.0, &backup).expect("import selected backup");
        assert_eq!((report.total, report.imported, report.skipped), (1, 1, 0));
        let library = ModLibrary::load(&destination.0).expect("reload destination");
        assert_eq!(library.store.packages.len(), 1);
        assert_eq!(library.store.packages[0].name, "Second Mod");
        assert!(!library.store.packages[0].enabled);

        let empty_destination = temp.0.join("nothing-selected.zip");
        let error = export_library_backup_selected(&manager, &empty_destination, &HashSet::new())
            .expect_err("empty selection cannot export");
        assert!(error.contains("没有选择要导出的模组"));
        assert!(!empty_destination.exists());
    }

    #[test]
    fn manager_root_is_retained_when_resolved_from_defaults() {
        let temp = TempDir::new("manager-root-default");
        let root = temp.0.join("LMManager");
        let mut manager = ModManager::default();
        manager.ensure_loaded_with(|| {
            fs::create_dir_all(&root).expect("create resolved manager root");
            Ok(root.clone())
        });
        assert_eq!(manager.manager_root().expect("manager root"), root);
        assert_eq!(manager.package_count().expect("package count"), 0);
        assert!(
            manager
                .backup_package_options()
                .expect("backup options")
                .is_empty()
        );
    }

    #[test]
    fn mods_grid_uses_three_two_or_one_columns() {
        assert_eq!(mods_grid_columns(900.0), 3);
        assert_eq!(mods_grid_columns(719.0), 2);
        assert_eq!(mods_grid_columns(459.0), 1);
        assert_eq!(mods_grid_card_width(900.0, 3), 289.0);
        assert!(mods_grid_card_height(289.0) > mods_grid_card_height(247.0));
    }

    #[test]
    fn manage_page_lists_library_entries_without_import_panel() {
        let (temp, manager_root, archive, mut library) = demo_library("manage-ui");
        library.import_archive(&archive).expect("import first mod");
        let second = manager_root.join("Downloads").join("Second Mod-2.zip");
        write_demo_archive(&second, "SecondMod", "Second Mod", "Example.SecondMod");
        let game = fake_game(&temp);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut manager = ModManager::from_root(manager_root);
        let texts = run_mods_frame(&ctx, &mut manager, &game);
        for expected in [
            "管理",
            "导入模组",
            "模组库",
            "配置保留",
            "Demo Mod",
            "模组开关",
            "暂无封面",
        ] {
            assert!(
                texts
                    .iter()
                    .any(|text| text == expected || text.contains(expected)),
                "missing text {expected:?} in {texts:#?}"
            );
        }
        assert!(!texts.iter().any(|text| {
            !matches!(text.as_str(), "全部启用" | "全部停用")
                && (text.contains("已启用") || text.contains("未启用") || text.contains("停用"))
        }));
        assert!(!texts.iter().any(|text| {
            text.contains("待导入的下载")
                || text.contains("Second Mod-2.zip")
                || text.contains("导入全部")
        }));
        assert!(ctx.read_response(Id::unique(("mods_toggle", 1))).is_some());
        assert!(
            ctx.read_response(Id::unique(("mods_open_folder", 1)))
                .is_some()
        );
        assert!(
            ctx.read_response(Id::unique("mods_open_library_folder"))
                .is_some()
        );
        assert!(
            ctx.read_response(Id::unique("mods_open_game_mods_folder"))
                .is_some()
        );
        let import_button = ctx
            .read_response(Id::unique(MODS_IMPORT_LOCAL_BUTTON_ID))
            .expect("local import button");
        let search_input = ctx
            .read_response(Id::unique(MODS_SEARCH_INPUT_ID))
            .expect("mod search input");
        assert!(import_button.rect.left() >= search_input.rect.right());
        assert!((import_button.rect.center().y - search_input.rect.center().y).abs() < 8.0);
        let hint_width = ctx.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(
                    MOD_SEARCH_HINT.to_owned(),
                    theme::regular(14.0),
                    theme::TEXT_MUTED,
                )
                .size()
                .x
        });
        let input_width = search_input.rect.width();
        assert!(
            input_width >= hint_width,
            "search placeholder does not fit: {input_width} < {hint_width}"
        );
        assert!(
            input_width <= hint_width + MOD_SEARCH_EXTRA_WIDTH + 4.0,
            "search field is wider than needed: {input_width} > {hint_width}"
        );
        assert!(ctx.read_response(Id::unique(("mods_remove", 1))).is_some());
        assert!(
            ctx.read_response(Id::unique(("mods_import", "Second Mod-2.zip")))
                .is_none()
        );
    }

    #[test]
    fn manage_page_imports_a_local_mod_archive_with_feedback() {
        let temp = TempDir::new("manage-local-import");
        let manager_root = temp.0.join("LMManager");
        fs::create_dir_all(&manager_root).expect("create manager root");
        let archive = temp.0.join("user-downloads").join("Local Mod-1.0.zip");
        write_demo_archive(&archive, "LocalMod", "Local Mod", "Example.LocalMod");
        let game = fake_game(&temp);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut manager = ModManager::from_root(manager_root);
        let texts = run_mods_frame(&ctx, &mut manager, &game);
        assert!(texts.iter().any(|text| text == "导入模组"));
        let button = ctx
            .read_response(Id::unique(MODS_IMPORT_LOCAL_BUTTON_ID))
            .expect("local import button");
        assert!(button.rect.is_positive());

        manager.import_local_archive(&archive);
        let texts = run_mods_frame_events(&ctx, &mut manager, &game, Vec::new(), 0.5);
        assert!(
            texts
                .iter()
                .any(|text| text == "已把“Local Mod”导入模组库。"),
            "unexpected import feedback: {texts:#?}"
        );
        assert!(texts.iter().any(|text| text == "Local Mod"));
        assert_eq!(manager.package_count().expect("package count"), 1);
        let library = manager.library.as_ref().expect("library");
        assert!(!library.store.packages[0].enabled);
        assert!(
            library.store.packages[0]
                .components
                .iter()
                .all(|component| component.link_name.is_none())
        );
        assert!(!game.join("Mods").exists());
        assert!(archive.exists(), "original local archive remains");

        let broken = temp.0.join("user-downloads").join("broken.zip");
        fs::write(&broken, b"not a zip").expect("write broken archive");
        manager.import_local_archive(&broken);
        let texts = run_mods_frame_events(&ctx, &mut manager, &game, Vec::new(), 0.8);
        assert!(
            texts
                .iter()
                .any(|text| text.starts_with("导入失败：broken.zip：")),
            "unexpected import error: {texts:#?}"
        );
        assert_eq!(manager.package_count().expect("package count"), 1);
    }

    #[test]
    fn manage_page_reports_update_import_and_preserved_state() {
        let (temp, manager_root) = two_package_library("manage-update-import");
        let new_manifest = manifest("Demo Mod", "Example.DemoMod", "1.1.0");
        let new_archive = temp.0.join("Demo Mod-1.1.0.zip");
        write_archive(
            &new_archive,
            &[
                ("DemoMod/manifest.json", new_manifest.as_str()),
                ("DemoMod/Mod.dll", "updated dll"),
            ],
        );
        let game = fake_game(&temp);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut manager = ModManager::from_root(manager_root);
        manager.import_local_archive(&new_archive);
        let texts = run_mods_frame_events(&ctx, &mut manager, &game, Vec::new(), 0.5);
        assert!(
            texts
                .iter()
                .any(|text| text == "已把“Demo Mod”更新到 1.1.0，配置与开关状态已保留。"),
            "unexpected update import feedback: {texts:#?}"
        );
        assert_eq!(manager.package_count().expect("package count"), 2);
        let package = manager
            .library
            .as_ref()
            .expect("library")
            .store
            .packages
            .iter()
            .find(|package| package.name == "Demo Mod")
            .expect("updated package");
        assert_eq!(package.version, "1.1.0");
        assert_eq!(package.id, 1);
        assert!(!package.enabled);
    }

    #[test]
    fn manage_page_bulk_buttons_enable_and_disable_every_mod() {
        let (temp, manager_root) = two_package_library("manage-bulk");
        let game = fake_game(&temp);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut manager = ModManager::from_root(manager_root);
        let _ = run_mods_frame(&ctx, &mut manager, &game);
        let enable_all = ctx
            .read_response(Id::unique(MODS_ENABLE_ALL_BUTTON_ID))
            .expect("enable all button")
            .rect;
        assert!(enable_all.is_positive());
        assert!(
            ctx.read_response(Id::unique(MODS_DISABLE_ALL_BUTTON_ID))
                .is_some()
        );

        click_mods_at(&ctx, &mut manager, &game, enable_all.center(), 1.0);
        let texts = run_mods_frame_events(&ctx, &mut manager, &game, Vec::new(), 1.5);
        assert!(
            texts.iter().any(|text| text.contains("已启用 2 个模组")),
            "unexpected bulk enable feedback: {texts:#?}"
        );
        assert!(
            manager
                .library
                .as_ref()
                .expect("library")
                .store
                .packages
                .iter()
                .all(|package| package.enabled)
        );
        assert!(is_directory_link(&game.join("Mods").join("DemoMod")));
        assert!(is_directory_link(&game.join("Mods").join("SecondMod")));

        let disable_all = ctx
            .read_response(Id::unique(MODS_DISABLE_ALL_BUTTON_ID))
            .expect("disable all button after enabling")
            .rect;
        click_mods_at(&ctx, &mut manager, &game, disable_all.center(), 2.0);
        let texts = run_mods_frame_events(&ctx, &mut manager, &game, Vec::new(), 2.5);
        assert!(
            texts.iter().any(|text| text.contains("已停用 2 个模组")),
            "unexpected bulk disable feedback: {texts:#?}"
        );
        assert!(
            manager
                .library
                .as_ref()
                .expect("library")
                .store
                .packages
                .iter()
                .all(|package| !package.enabled)
        );
        assert!(!game.join("Mods").join("DemoMod").exists());
        assert!(!game.join("Mods").join("SecondMod").exists());
    }

    #[test]
    fn version_comparison_handles_trailing_zeros_prereleases_and_unknown_formats() {
        let cases = [
            ("1.0.0", "1", VersionComparison::Same),
            ("3.2.0", "3.2", VersionComparison::Same),
            ("1.0.0.0.0", "1", VersionComparison::Same),
            ("1.0.0", "1.0.0+build.4", VersionComparison::Same),
            ("1.1.1", "1.1.0", VersionComparison::LocalNewer),
            ("1.18.4", "1.18.4-beta1", VersionComparison::LocalNewer),
            ("1.0.0", "1.0.0-beta1", VersionComparison::LocalNewer),
            ("1.0.0-beta1", "1.0.0", VersionComparison::NexusNewer),
            ("v1.2.0", "1.3.0", VersionComparison::NexusNewer),
            ("2.0.0", "v1.9.9", VersionComparison::LocalNewer),
            ("1.0.0.1", "1.0.0", VersionComparison::LocalNewer),
            (
                "1.0.0-beta.2",
                "1.0.0-beta.10",
                VersionComparison::NexusNewer,
            ),
            ("1.0.0-beta1", "1.0.0-alpha9", VersionComparison::LocalNewer),
            ("nightly", "1.0.0", VersionComparison::Unknown),
            ("1.0.0", "", VersionComparison::Unknown),
            ("1.0.0-", "1.0.0", VersionComparison::Unknown),
            ("1.0.0-beta?", "1.0.0-beta1", VersionComparison::Unknown),
        ];
        for (installed, nexus, expected) in cases {
            assert_eq!(
                compare_installed_with_nexus(installed, nexus),
                expected,
                "comparison for installed {installed:?} and Nexus {nexus:?}"
            );
        }
    }

    #[test]
    fn update_report_classifies_candidates_and_batches_unique_ids() {
        let candidates = vec![
            update_candidate(1, "Alpha", "1.0.0", 10),
            update_candidate(2, "Beta", "1.1.1", 20),
            update_candidate(3, "Gamma", "2.0.0", 30),
            update_candidate(4, "Delta", "1.0.0", 40),
            update_candidate(5, "Epsilon", "nightly", 50),
            update_candidate(6, "Zeta", "1.0.0", 60),
        ];
        let mut delivered_chunks = Vec::new();
        let report = build_mod_update_report(&candidates, 3, 2, |ids| {
            delivered_chunks.push(ids.to_vec());
            Ok(ids
                .iter()
                .filter_map(|mod_id| {
                    let version = match *mod_id {
                        10 => Some("1"),
                        20 => Some("1.1.2"),
                        30 => Some("1.5.0"),
                        40 => Some("next"),
                        50 => Some("1.0.0"),
                        _ => None,
                    }?;
                    Some(NexusModVersion {
                        mod_id: *mod_id,
                        version: version.to_owned(),
                    })
                })
                .collect())
        });

        assert_eq!(
            delivered_chunks,
            vec![vec![10, 20], vec![30, 40], vec![50, 60]]
        );
        assert_eq!(report.checked, 6);
        assert_eq!(report.without_nexus, 3);
        assert_eq!(report.up_to_date, 1);
        assert_eq!(report.local_newer, 1);
        assert_eq!(report.failed, 0);
        assert!(report.errors.is_empty());
        assert_eq!(report.updates.len(), 1);
        assert_eq!(report.updates[0].package_name, "Beta");
        assert_eq!(report.updates[0].installed_version, "1.1.1");
        assert_eq!(report.updates[0].nexus_version.as_deref(), Some("1.1.2"));
        assert_eq!(report.updates[0].nexus_mod_id, 20);
        assert_eq!(report.unknown.len(), 3);
        assert_eq!(report.unknown[0].package_name, "Delta");
        assert_eq!(report.unknown[0].nexus_version.as_deref(), Some("next"));
        assert_eq!(report.unknown[1].package_name, "Epsilon");
        assert_eq!(report.unknown[1].nexus_version.as_deref(), Some("1.0.0"));
        assert_eq!(report.unknown[2].package_name, "Zeta");
        assert_eq!(report.unknown[2].nexus_version, None);
    }

    #[test]
    fn update_report_counts_failed_chunks_once_per_error() {
        let candidates = vec![
            update_candidate(1, "Alpha", "1.0.0", 10),
            update_candidate(2, "Beta", "1.0.0", 20),
            update_candidate(3, "Gamma", "1.0.0", 30),
        ];
        let mut attempts = 0usize;
        let report = build_mod_update_report(
            &candidates,
            0,
            1,
            |_ids| -> Result<Vec<NexusModVersion>, String> {
                attempts += 1;
                Err("Nexus Mods 暂时不可用。".to_owned())
            },
        );
        assert_eq!(attempts, 3);
        assert_eq!(report.checked, 3);
        assert_eq!(report.failed, 3);
        assert!(report.updates.is_empty());
        assert!(report.unknown.is_empty());
        assert_eq!(report.up_to_date, 0);
        assert_eq!(report.errors, vec!["Nexus Mods 暂时不可用。".to_owned()]);
    }

    #[test]
    fn manage_page_update_check_requires_api_key_without_starting_job() {
        let (temp, manager_root) = two_package_library("manage-updates-no-key");
        let game = fake_game(&temp);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut manager = ModManager::from_root(manager_root);
        manager.ensure_loaded();
        manager.library.as_mut().expect("library").store.packages[0].components[0].nexus_mod_id =
            Some(1915);

        let texts = run_mods_frame(&ctx, &mut manager, &game);
        let button = ctx
            .read_response(Id::unique(MODS_CHECK_UPDATES_BUTTON_ID))
            .expect("check updates button")
            .rect;
        assert!(button.is_positive());
        assert!(
            texts
                .iter()
                .any(|text| matches!(text.as_str(), "全部启用" | "全部停用" | "检查更新")),
            "unexpected library actions: {texts:#?}"
        );

        click_mods_at(&ctx, &mut manager, &game, button.center(), 1.0);
        let texts = run_mods_frame_events(&ctx, &mut manager, &game, Vec::new(), 1.5);
        assert!(
            texts
                .iter()
                .any(|text| text.contains("尚未配置 Nexus Mods API Key")),
            "missing API key feedback: {texts:#?}"
        );
        assert!(manager.update_job.is_none());
        assert!(manager.update_report.is_none());
    }

    #[test]
    fn manage_page_renders_update_report_and_file_page_action() {
        let (temp, manager_root) = two_package_library("manage-updates-report");
        let game = fake_game(&temp);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut manager = ModManager::from_root(manager_root);
        manager.update_report = Some(ModUpdateReport {
            checked: 3,
            updates: vec![ModUpdateEntry {
                package_id: 99,
                package_name: "Imaginary Update Mod".to_owned(),
                installed_version: "1.0.0".to_owned(),
                nexus_version: Some("1.2.0".to_owned()),
                nexus_mod_id: 1915,
            }],
            up_to_date: 1,
            local_newer: 0,
            unknown: vec![ModUpdateEntry {
                package_id: 100,
                package_name: "Imaginary Unknown Mod".to_owned(),
                installed_version: "0.9.0".to_owned(),
                nexus_version: Some("next".to_owned()),
                nexus_mod_id: 541,
            }],
            failed: 1,
            without_nexus: 2,
            errors: vec!["无法连接 Nexus Mods：测试错误".to_owned()],
        });

        let texts = run_mods_frame(&ctx, &mut manager, &game);
        for expected in [
            "更新检查",
            "发现更新",
            "可更新（1）",
            "Imaginary Update Mod",
            "已安装 v1.0.0 → Nexus v1.2.0",
            "打开文件页",
            "需要确认（1）",
            "Imaginary Unknown Mod：已安装 v0.9.0，Nexus vnext，版本格式无法自动比较。",
            "无法连接 Nexus Mods：测试错误",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing update report text {expected:?} in {texts:#?}"
            );
        }
        assert!(texts.iter().any(|text| text.contains(
            "已检查 3 个模组：1 个可更新，1 个已是最新，0 个本地版本更高，1 个需要确认，1 个检查失败。"
        )));
        assert!(
            texts
                .iter()
                .any(|text| text.contains("另有 2 个模组没有 Nexus 编号，未参与检查。"))
        );
        assert!(
            ctx.read_response(Id::unique(("mods_update_open_files", 99)))
                .is_some()
        );
        assert_eq!(
            nexus_mod_files_url(1915),
            "https://www.nexusmods.com/stardewvalley/mods/1915?tab=files"
        );
    }

    #[test]
    fn library_changes_clear_stale_update_results() {
        let (temp, manager_root) = two_package_library("manage-updates-clear");
        let game = fake_game(&temp);
        let mut manager = ModManager::from_root(manager_root);
        manager.ensure_loaded();

        manager.update_report = Some(ModUpdateReport::default());
        manager.reload_library();
        assert!(manager.update_report.is_none());

        let extra = temp.0.join("Third Mod-3.zip");
        write_demo_archive(&extra, "ThirdMod", "Third Mod", "Example.ThirdMod");
        manager.update_report = Some(ModUpdateReport::default());
        let _ = manager.import_paths_summary(&[extra], false);
        assert!(manager.update_report.is_none());
        assert_eq!(manager.package_count().expect("package count"), 3);

        manager.update_report = Some(ModUpdateReport::default());
        manager.handle_action(ModAction::Remove(1), &game, None);
        assert!(manager.update_report.is_none());
        assert_eq!(manager.package_count().expect("package count"), 2);
    }

    #[test]
    fn manage_search_matches_name_author_version_and_unique_id() {
        let package = ModPackage {
            id: 1,
            name: "Automated Chests".to_owned(),
            version: "2.4.1".to_owned(),
            author: "Pathoschild".to_owned(),
            source_archive: "Automated Chests-1.0.0.zip".to_owned(),
            previous_source_archives: Vec::new(),
            components: vec![ModComponent {
                relative_dir: "AutomatedChests".to_owned(),
                name: "Automated Chests Core".to_owned(),
                version: "2.4.1".to_owned(),
                author: "Pathoschild".to_owned(),
                unique_id: "Pathoschild.AutomatedChests".to_owned(),
                link_name: None,
                nexus_mod_id: Some(1234),
                required_dependencies: Vec::new(),
            }],
            enabled: true,
            deployed_mods_dir: None,
        };
        for query in [
            "automated",
            "CHESTS",
            "pathoschild",
            "2.4.1",
            "pathoschild.automatedchests",
            "1234",
            "core automated",
            "  pathoschild   chests  ",
        ] {
            assert!(
                package_matches_search(&package, &mod_search_terms(query)),
                "query {query:?} should match"
            );
        }
        for query in ["not-there", "automated missingword", "9999"] {
            assert!(
                !package_matches_search(&package, &mod_search_terms(query)),
                "query {query:?} should not match"
            );
        }
        assert!(package_matches_search(&package, &mod_search_terms("   ")));
    }

    #[test]
    fn manage_search_filters_cards_and_clear_restores_all_mods() {
        let (temp, manager_root, archive, mut library) = demo_library("manage-search");
        library.import_archive(&archive).expect("import first mod");
        let second = manager_root.join("Downloads").join("Second Mod-2.zip");
        write_demo_archive(&second, "SecondMod", "Second Mod", "Example.SecondMod");
        library.import_archive(&second).expect("import second mod");
        drop(library);
        let game = fake_game(&temp);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut manager = ModManager::from_root(manager_root);

        let texts = run_mods_frame(&ctx, &mut manager, &game);
        assert!(
            ctx.read_response(Id::unique(MODS_SEARCH_INPUT_ID))
                .is_some()
        );
        assert!(texts.iter().any(|text| text == "共 2 个"));

        manager.mod_query = "second".to_owned();
        let texts = run_mods_frame(&ctx, &mut manager, &game);
        assert!(texts.iter().any(|text| text.contains("Second Mod")));
        assert!(!texts.iter().any(|text| text == "Demo Mod"));
        assert!(texts.iter().any(|text| text == "找到 1 / 2 个模组"));
        assert!(ctx.read_response(Id::unique(("mods_toggle", 2))).is_some());

        manager.mod_query = "EXAMPLE.DEMOMOD".to_owned();
        let texts = run_mods_frame(&ctx, &mut manager, &game);
        assert!(texts.iter().any(|text| text == "Demo Mod"));
        assert!(!texts.iter().any(|text| text.contains("Second Mod")));
        assert!(texts.iter().any(|text| text == "找到 1 / 2 个模组"));

        manager.mod_query = "missing-mod".to_owned();
        let texts = run_mods_frame(&ctx, &mut manager, &game);
        assert!(texts.iter().any(|text| text == "没有找到匹配的模组"));
        assert!(texts.iter().any(|text| text == "找到 0 / 2 个模组"));
        assert!(texts.iter().any(|text| text == "清空搜索"));
        assert!(
            ctx.read_response(Id::unique(MODS_EMPTY_SEARCH_CLEAR_BUTTON_ID))
                .is_some()
        );
        let clear_rect = ctx
            .read_response(Id::unique(MODS_EMPTY_SEARCH_CLEAR_BUTTON_ID))
            .expect("empty search clear button")
            .rect;
        click_mods_at(&ctx, &mut manager, &game, clear_rect.center(), 1.0);
        assert!(manager.mod_query.is_empty());
        let texts = run_mods_frame_events(&ctx, &mut manager, &game, Vec::new(), 1.5);
        assert!(texts.iter().any(|text| text == "Demo Mod"));
        assert!(texts.iter().any(|text| text == "Second Mod"));
        assert!(!texts.iter().any(|text| text == "没有找到匹配的模组"));
        assert!(ctx.read_response(Id::unique(("mods_toggle", 1))).is_some());
        assert!(ctx.read_response(Id::unique(("mods_toggle", 2))).is_some());
    }
}
