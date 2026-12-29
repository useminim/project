//! Application desktop minim : mise en place du runtime Tauri.

pub mod account;
pub mod commands;
pub mod diagnostics;
pub mod error;
pub mod folders;
pub mod ingestion;
pub mod keychain;
pub mod logging;
pub mod pdf;
pub mod storage;

use std::sync::Arc;

use minim_core::ports::{StdFileSystem, SystemClock, UlidGenerator};
use minim_core::{
    AccountService, HistoryService, IngestionService, IngestionStores, TrialService,
    WorkflowService,
};
use tauri::{Emitter as _, Manager};

use crate::commands::account::Account;
use crate::commands::history::History;
use crate::commands::ingestion::Ingestion;
use crate::commands::trials::Trials;
use crate::commands::waiting_zone::WaitingZone;
use crate::commands::workflows::Workflows;

/// Construit et exécute l'application Tauri jusqu'à la fermeture de la dernière fenêtre.
///
/// Les logs sont installés au démarrage dans le dossier de logs de
/// l'application ; leur garde est conservée dans l'état de Tauri. Le stockage
/// local chiffré est ensuite ouvert dans le dossier local de l'application
/// (non itinérant sous Windows), et le processus PDFium préparé.
///
/// Lancé avec l'argument `--pdf-worker`, l'exécutable devient le processus
/// PDFium (D-36) : il traite les demandes de l'application et s'arrête avec
/// elle, sans ouvrir de fenêtre.
///
/// # Erreurs
///
/// Renvoie une erreur si le runtime Tauri ne parvient pas à démarrer, ou si
/// les logs ne peuvent pas être installés.
pub fn run() -> tauri::Result<()> {
    if let Some(code) = minim_extract::serve_if_requested(std::env::args_os()) {
        std::process::exit(code);
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let folders = folders::resolve(app)?;
            // Build des tests de bout en bout seulement : la page peut émettre
            // l'événement de dépôt de fichiers, que WebDriver ne sait pas
            // produire. La capability des installeurs reste inchangée.
            #[cfg(feature = "e2e")]
            app.add_capability(
                tauri::ipc::CapabilityBuilder::new("e2e")
                    .window("main")
                    .permission("core:event:allow-emit"),
            )?;
            let guard = logging::init(&folders.logs)?;
            app.manage(guard);
            let info = diagnostics::DiagnosticInfo::current();
            tracing::info!(
                version = info.app_version,
                os = info.os,
                arch = info.arch,
                "démarrage de minim"
            );

            let storage = storage::open(&folders.data, folders.key_storage);
            tracing::info!(
                available = storage.status.available,
                reduced_protection = storage.status.reduced_protection,
                recovered = ?storage.status.recovered,
                "stockage local"
            );
            let worker = pdf::prepare(&app.path().resource_dir()?);
            let converter = pdf::converter(worker.as_ref());
            if let Some(worker) = worker {
                app.manage(worker);
            }

            let clock = Arc::new(SystemClock);
            let ids = Arc::new(UlidGenerator);
            let workflows = storage.repositories.as_ref().map(|repositories| {
                WorkflowService::new(
                    Arc::clone(&repositories.workflows),
                    clock.clone(),
                    ids.clone(),
                )
            });
            let local_date: minim_core::trial::LocalDate =
                Arc::new(|date: chrono::DateTime<chrono::Utc>| {
                    date.with_timezone(&chrono::Local).date_naive()
                });
            let trials = storage.repositories.as_ref().zip(workflows.clone()).map(
                |(repositories, workflows)| {
                    TrialService::new(
                        workflows,
                        Arc::clone(&repositories.execution_logs),
                        Arc::clone(&converter),
                        clock.clone(),
                        ids.clone(),
                        Arc::clone(&local_date),
                    )
                },
            );
            let ingestion_service = storage.repositories.as_ref().map(|repositories| {
                IngestionService::new(
                    IngestionStores {
                        documents: Arc::clone(&repositories.documents),
                        waiting_zone: Arc::clone(&repositories.waiting_zone),
                        workflows: Arc::clone(&repositories.workflows),
                        logs: Arc::clone(&repositories.execution_logs),
                        copies: Arc::clone(&repositories.copies),
                    },
                    Arc::new(StdFileSystem),
                    Arc::clone(&converter),
                    clock.clone(),
                    ids.clone(),
                    Arc::clone(&local_date),
                )
            });
            let ingestion = ingestion_service
                .clone()
                .and_then(|service| start_ingestion(app.handle(), service));
            let accounts = account::provider();
            let sessions: Arc<dyn minim_core::ports::SessionStore> = match folders.key_storage {
                storage::KeyStorage::Keychain => Arc::new(account::KeychainSessionStore),
                storage::KeyStorage::File => Arc::new(account::MemorySessionStore::default()),
            };
            tracing::info!(configured = accounts.is_some(), "comptes");
            app.manage(Account(AccountService::new(
                accounts,
                sessions,
                clock.clone(),
            )));
            app.manage(Workflows(workflows));
            app.manage(Trials(trials));
            app.manage(Ingestion(ingestion));
            app.manage(WaitingZone(ingestion_service));
            let history = storage.repositories.as_ref().map(|repositories| {
                HistoryService::new(
                    Arc::clone(&repositories.execution_logs),
                    Arc::clone(&repositories.documents),
                    Arc::clone(&repositories.settings),
                    Arc::new(StdFileSystem),
                    clock.clone(),
                )
            });
            if let Some(history) = &history {
                // Rétention du journal : les exécutions trop anciennes partent
                // au démarrage.
                match history.purge() {
                    Ok(0) => {}
                    Ok(removed) => tracing::info!(removed, "journal purgé"),
                    Err(error) => tracing::warn!(%error, "purge du journal impossible"),
                }
            }
            app.manage(History(history));
            app.manage(storage);
            Ok(())
        })
        .invoke_handler(commands::handler())
        .run(context())
}

/// Contexte de l'application, généré depuis `tauri.conf.json`.
fn context() -> tauri::Context {
    #[cfg_attr(not(feature = "e2e"), allow(unused_mut))]
    let mut context = tauri::generate_context!();
    #[cfg(feature = "e2e")]
    if let Some(extra) = std::env::var(WEBVIEW2_ARGUMENTS_VARIABLE)
        .ok()
        .filter(|extra| !extra.trim().is_empty())
    {
        for window in &mut context.config_mut().app.windows {
            window.additional_browser_args = Some(webview2_arguments(&extra));
        }
    }
    context
}

/// Variable lue par WebView2 pour ajouter des arguments à sa ligne de
/// commande. Elle est ignorée dès que l'application fixe ses propres
/// arguments, ce que fait Tauri : le build `e2e` la transmet donc lui-même,
/// pour ouvrir le port de débogage auquel msedgedriver s'attache.
#[cfg(feature = "e2e")]
const WEBVIEW2_ARGUMENTS_VARIABLE: &str = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";

/// Arguments par défaut de Tauri pour WebView2, suivis de `extra`.
#[cfg(feature = "e2e")]
fn webview2_arguments(extra: &str) -> String {
    format!(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
         --autoplay-policy=no-user-gesture-required {}",
        extra.trim()
    )
}

/// Démarre la file de traitement, puis y place les documents laissés en
/// attente par la session précédente (arrêt brutal compris).
fn start_ingestion(
    app: &tauri::AppHandle,
    service: IngestionService,
) -> Option<ingestion::IngestionQueue> {
    let handle = app.clone();
    let emit: ingestion::Emit = Arc::new(move |event| {
        let sent = match event {
            ingestion::IngestionEvent::Progress(progress) => {
                handle.emit(ingestion::INGESTION_PROGRESS, progress)
            }
            ingestion::IngestionEvent::Finished(summary) => {
                commands::waiting_zone::changed(&handle);
                handle.emit(ingestion::INGESTION_FINISHED, summary)
            }
        };
        if let Err(error) = sent {
            tracing::warn!(%error, "événement de traitement non transmis");
        }
    });
    match service.purge_orphan_copies() {
        Ok(0) => {}
        Ok(removed) => tracing::info!(removed, "copies chiffrées orphelines supprimées"),
        Err(error) => tracing::warn!(%error, "purge des copies chiffrées impossible"),
    }
    let pending = service.resume_interrupted();
    let queue = match ingestion::IngestionQueue::start(
        service,
        ingestion::IngestionLimits::default(),
        emit,
    ) {
        Ok(queue) => queue,
        Err(error) => {
            tracing::error!(%error, "file de traitement non démarrée");
            return None;
        }
    };
    match pending {
        Ok(ids) if !ids.is_empty() => {
            tracing::info!(documents = ids.len(), "reprise des documents en attente");
            if let Err(error) = queue.submit(ingestion::Work::Documents(ids)) {
                tracing::warn!(%error, "reprise des documents impossible");
            }
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(%error, "reprise des documents impossible"),
    }
    Some(queue)
}

#[cfg(all(test, feature = "e2e"))]
mod tests {
    use super::webview2_arguments;

    #[test]
    fn webview2_arguments_keep_the_tauri_defaults() {
        assert_eq!(
            webview2_arguments(" --remote-debugging-port=9223 "),
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
             --autoplay-policy=no-user-gesture-required --remote-debugging-port=9223"
        );
    }
}
