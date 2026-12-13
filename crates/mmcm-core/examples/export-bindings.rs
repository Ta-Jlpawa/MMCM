use std::{fs, path::Path};

use mmcm_core::domain::*;
use ts_rs::{Config, TS};

// 由 Rust 定义生成契约，检查模式拒绝前端类型漂移。
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .ok_or("无法确定项目目录")?;
    let config = Config::default();
    let config_types = [
        ConfigFormat::decl(&config),
        ConfigValueKind::decl(&config),
        ConfigValue::decl(&config),
        ConfigEntry::decl(&config),
        ConfigReadOnlyReason::decl(&config),
        ConfigInspection::decl(&config),
        ConfigEdit::decl(&config),
        ConfigKeyChange::decl(&config),
        ConfigDifferenceKind::decl(&config),
        ConfigDifference::decl(&config),
        ConfigPatchPreview::decl(&config),
    ];
    let targets = [
        (
            "Modpack.ts",
            vec![
                PackEstimate::decl(&config),
                PackPicker::decl(&config),
                PackSelection::decl(&config),
                PackFormat::decl(&config),
                PackModMode::decl(&config),
                EnvironmentSpec::decl(&config),
                PackMetadata::decl(&config),
                PackHashes::decl(&config),
                PackFileSource::decl(&config),
                PackFile::decl(&config),
                PackDefinition::decl(&config),
                PackEntry::decl(&config),
                PackEntryPage::decl(&config),
                PackInspectRequest::decl(&config),
                PackInspection::decl(&config),
                PackExecuteOptions::decl(&config),
                PackImportSettings::decl(&config),
                PackState::decl(&config),
                MissingPackMod::decl(&config),
                JavaDownloadOffer::decl(&config),
                PackQuestion::decl(&config),
                PackDecision::decl(&config),
                PackOutcome::decl(&config),
                PackDownloadProgress::decl(&config),
                PackProgress::decl(&config),
            ],
        ),
        (
            "Commands.ts",
            vec![
                UiMessage::decl(&config),
                CommandError::decl(&config),
                OperationNotice::decl(&config),
                ChangeScope::decl(&config),
                ApplyMode::decl(&config),
                InstanceActionKind::decl(&config),
                AppendStrategy::decl(&config),
                OnlineState::decl(&config),
                OnlineItemState::decl(&config),
            ],
        ),
        (
            "Migration.ts",
            vec![
                MigrationRoot::decl(&config),
                MigrationMode::decl(&config),
                MigrationItem::decl(&config),
                MigrationDiscovery::decl(&config),
                MigrationRequest::decl(&config),
                MigrationPreview::decl(&config),
                MigrationEstimate::decl(&config),
                MigrationProgress::decl(&config),
                MigrationOutcome::decl(&config),
            ],
        ),
        (
            "Online.ts",
            vec![
                ModPlatform::decl(&config),
                ProjectRef::decl(&config),
                FileRef::decl(&config),
                SourcePolicy::decl(&config),
                ChecksumAlgorithm::decl(&config),
                FileChecksum::decl(&config),
                PlatformSettingsStatus::decl(&config),
                DownloadSource::decl(&config),
                DownloadSources::decl(&config),
                OnlineDependency::decl(&config),
                RemoteFile::decl(&config),
                RemoteVersion::decl(&config),
                OnlineProject::decl(&config),
                FileOnlineInfo::decl(&config),
                ModInformation::decl(&config),
                OnlineCandidate::decl(&config),
                OnlineItem::decl(&config),
                OnlineTask::decl(&config),
                OnlineProgress::decl(&config),
                OnlineRequest::decl(&config),
                OnlineAction::decl(&config),
            ],
        ),
        (
            "Library.ts",
            vec![
                LibraryFile::decl(&config),
                GroupEntry::decl(&config),
                ModGroup::decl(&config),
                ManagedInstance::decl(&config),
                ManagedGameRoot::decl(&config),
                LibraryCatalog::decl(&config),
                InstanceDirectorySnapshot::decl(&config),
                AppendRecord::decl(&config),
                MigrationSummary::decl(&config),
                AppendChange::decl(&config),
                InstanceFile::decl(&config),
                InstanceFileState::decl(&config),
                LibraryIntent::decl(&config),
                LibraryPreview::decl(&config),
                LibraryOutcome::decl(&config),
            ],
        ),
        (
            "ModOperations.ts",
            vec![
                ModAction::decl(&config),
                ModOperationRequest::decl(&config),
                ImpactLevel::decl(&config),
                ModImpact::decl(&config),
                FileStep::decl(&config),
                ModOperationPreview::decl(&config),
                FileOperationRecord::decl(&config),
            ],
        ),
        (
            "Instances.ts",
            vec![
                LoaderKind::decl(&config),
                RuntimeSide::decl(&config),
                InstanceEnvironment::decl(&config),
                InstanceRecord::decl(&config),
                ModDependency::decl(&config),
                ModDeclaration::decl(&config),
                ModArtifact::decl(&config),
                ModSummary::decl(&config),
                ConfigScope::decl(&config),
                ConfigSummary::decl(&config),
                ScanReport::decl(&config),
                ScanState::decl(&config),
                ScanTask::decl(&config),
                ModPage::decl(&config),
                ModListFilter::decl(&config),
                ConfigPage::decl(&config),
            ],
        ),
        ("BootstrapInfo.ts", vec![BootstrapInfo::decl(&config)]),
        ("Config.ts", config_types.to_vec()),
        (
            "Operations.ts",
            vec![
                OperationState::decl(&config),
                OperationKind::decl(&config),
                OperationRecord::decl(&config),
                CommitDisposition::decl(&config),
                CommitOutcome::decl(&config),
                RecoveryStatus::decl(&config),
                RecoveryInspection::decl(&config),
            ],
        ),
    ];
    let check = std::env::args().any(|argument| argument == "--check");
    for (filename, declarations) in targets {
        let target = root.join("src/lib/generated").join(filename);
        let content = format!(
            "// 此文件由 pnpm bindings 生成，请勿手动修改。\n\n{}{}\n",
            if filename == "Modpack.ts" {
                "import type { LoaderKind } from './Instances';\nimport type { FileRef } from './Online';\nimport type { UiMessage, ChangeScope, CommandError } from './Commands';\n\n"
            } else if filename == "Online.ts" {
                "import type { InstanceEnvironment, ModDeclaration, LoaderKind } from './Instances';\nimport type { LibraryPreview, LibraryOutcome } from './Library';\nimport type { UiMessage, OnlineState, OnlineItemState, AppendStrategy, CommandError } from './Commands';\n\n"
            } else if filename == "Migration.ts" {
                "import type { UiMessage, ChangeScope } from './Commands';\n\n"
            } else if filename == "Instances.ts" {
                "import type { ConfigFormat } from './Config';\n\n"
            } else if filename == "Library.ts" {
                "import type { InstanceEnvironment, LoaderKind, ModDeclaration } from './Instances';\nimport type { UiMessage, ApplyMode, InstanceActionKind, OperationNotice, ChangeScope } from './Commands';\n\n"
            } else if filename == "ModOperations.ts" {
                "import type { OperationState } from './Operations';\n\n"
            } else {
                ""
            },
            declarations
                .into_iter()
                .map(|declaration| format!("export {declaration}"))
                .collect::<Vec<_>>()
                .join("\n\n")
        );
        if check {
            if fs::read_to_string(&target)? != content {
                return Err("前后端契约已变化，请运行 pnpm bindings".into());
            }
        } else {
            fs::create_dir_all(target.parent().ok_or("无法确定类型目录")?)?;
            fs::write(target, content)?;
        }
    }
    if check {
        println!("前后端契约一致");
    }
    Ok(())
}
