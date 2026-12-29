//! Autotestes fora do macOS. Os do `selftest.rs` usam o WebKit e o `screencapture`; aqui só há a `livesconfig`:
//! salvar a config das lives pela própria janela (o IPC de verdade), que no Windows travava o deck.

use crate::{deck, webkit};
use std::{fmt::Write as _, time::Duration};
use tauri::{AppHandle, Manager};

pub fn start(app: AppHandle, phase: String) {
    if phase != "livesconfig" {
        eprintln!("[selftest] a fase {phase} só roda no macOS");
        return app.exit(2);
    }
    tauri::async_runtime::spawn(async move {
        let mut report = Report { text: String::new(), failed: false, path: deck::data_dir(&app).join("selftest-livesconfig.txt") };
        lives_config_save(&app, &mut report).await;
        app.exit(if report.failed { 1 } else { 0 });
    });
}

struct Report {
    text: String,
    failed: bool,
    path: std::path::PathBuf,
}

impl Report {
    /// Grava a cada linha: com a main thread travada o app não chega a sair sozinho.
    fn check(&mut self, ok: bool, what: impl AsRef<str>) {
        let _ = writeln!(self.text, "{} {}", if ok { "OK" } else { "FALHOU" }, what.as_ref());
        let _ = std::fs::write(&self.path, &self.text);
        self.failed |= !ok;
    }
}

async fn responds(app: &AppHandle) -> bool {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let sent = app.run_on_main_thread(move || {
        let _ = tx.send(());
    });
    sent.is_ok() && tokio::time::timeout(Duration::from_secs(10), rx).await.is_ok()
}

/// O `add_child` devolve Ok mesmo quando a webview não nasce: só rodar um script prova que ela existe.
/// Espera até 60 s, porque em máquina lenta a primeira criação demora.
async fn webview_alive(app: &AppHandle, label: &str) -> (bool, String) {
    let start = std::time::Instant::now();
    loop {
        let result = match app.get_webview(label) {
            Some(webview) => webkit::call_async(&webview, "return true;", Duration::from_secs(5)).await.map(drop),
            None => Err("sem webview".to_owned()),
        };
        let secs = start.elapsed().as_secs();
        match result {
            Ok(()) => return (true, format!("em {secs} s")),
            Err(err) if secs >= 60 => return (false, format!("após {secs} s: {err}")),
            Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    }
}

/// A janela de lives já aberta, depois salva duas vezes. Em cada passo a conta fica com a janela e o app
/// segue respondendo.
async fn lives_config_save(app: &AppHandle, report: &mut Report) {
    let id = app.state::<deck::Deck>().accounts()[0].id;
    app.state::<deck::Deck>().update(|c| {
        c.lives.kick_channels = vec!["yetz".to_owned()];
        c.lives.twitch_slots = 0;
        c.lives.kick_slots = 1;
    });
    deck::create_pages(app, move |app| crate::lives::open(app, id));
    for (label, what) in [("deck".to_owned(), "a interface do deck"), (crate::accounts::label(&id), "a página da conta")] {
        let (alive, how) = webview_alive(app, &label).await;
        report.check(alive, format!("janela principal: {what} existe ({how})"));
    }
    tokio::time::sleep(Duration::from_secs(6)).await;
    report.check(crate::lives::has_window(app, id), "antes de salvar: a janela de lives existe");

    for when in ["1ª vez que salva", "2ª vez que salva"] {
        crate::lives_config::open(app);
        tokio::time::sleep(Duration::from_secs(3)).await;
        let Some(window) = app.get_webview_window("lives-config") else {
            return report.check(false, format!("{when}: a config das lives não abriu"));
        };
        // Sem esperar a resposta: salvar fecha a janela que chamou.
        let script = "setTimeout(() => window.__TAURI_INTERNALS__.invoke('lives_config_set', { form: { twitch: '', kick: 'yetz', twitchSlots: 0, kickSlots: 1, claimChest: false, accounts: [] } }), 300); return true;";
        let sent = webkit::call_async(window.as_ref(), script, Duration::from_secs(5)).await;
        report.check(sent.is_ok(), format!("{when}: salvar foi chamado ({sent:?})"));
        tokio::time::sleep(Duration::from_secs(6)).await;
        let alive = responds(app).await;
        report.check(alive, format!("{when}: o app segue respondendo"));
        if !alive {
            return;
        }
        report.check(crate::lives::has_window(app, id), format!("{when}: a conta fica com a janela de lives"));
    }
}
