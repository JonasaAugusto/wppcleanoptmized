//! Wrapper do WhatsApp Web: janelas das contas, bandeja, notificações e CSS.
//!
//! A página é remota e nenhuma capability é declarada em `tauri.conf.json`, então
//! ela não tem permissão para chamar nenhum comando IPC do Tauri. Os comandos
//! de `lock` só servem à janela local de bloqueio e conferem o rótulo dela.

mod accounts;
mod ask;
mod badge;
mod bridge;
mod download_name;
mod downloads;
mod lock;
mod memory;
mod native;
mod origin;
mod permissions;
mod prompt;
mod settings;
mod sync;
mod unread;
mod update;

use std::sync::atomic::{AtomicUsize, Ordering};

use tauri::{
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    webview::{NewWindowFeatures, NewWindowResponse},
    AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_window_state::{AppHandleExt, StateFlags};

use origin::Destination;

pub(crate) const APP_NAME: &str = "WhatsApp Lite";
/// Janela da conta principal; as extras usam `conta-<id>` (accounts.rs).
pub(crate) const MAIN_WINDOW: &str = "main";
const TRAY_ID: &str = "tray";
const UPSELL_SCRIPT: &str = include_str!("inject/upsell.js");
/// Expressão `(function (initial) {...})`, chamada com as preferências salvas.
const UI_SCRIPT: &str = include_str!("inject/ui.js");

/// A visibilidade fica de fora: fechar manda para a bandeja, e a próxima
/// execução não deve nascer escondida por causa disso.
pub(crate) fn saved_state() -> StateFlags {
    StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED
}

pub fn run() {
    tauri::Builder::default()
        // Precisa ser o primeiro plugin registrado.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app)
        }))
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(saved_state())
                .with_filter(|label| accounts::id_for_label(label).is_some())
                .build(),
        )
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(lock::LockState::default())
        .manage(sync::Pending::default())
        .manage(update::Pending::default())
        .manage(memory::State::default())
        .manage(prompt::State::default())
        .manage(downloads::Shared::default())
        .invoke_handler(tauri::generate_handler![
            lock::lock_info,
            lock::unlock,
            lock::set_password,
            lock::set_lock_options,
            lock::close_lock_settings,
        ])
        .setup(|app| {
            let config = app.path().app_config_dir().ok();
            let path = config.as_ref().map(|dir| dir.join("settings.json"));
            app.manage(settings::Store::load(path));
            let path = config.as_ref().map(|dir| dir.join("accounts.json"));
            app.manage(accounts::State::load(path));
            let lock_settings = app.state::<settings::Store>().get().lock;
            let start_locked = lock_settings.on_start && lock_settings.has_password();
            create_tray(app.handle())?;
            // A conta que estava na frente abre agora; as outras logo depois.
            let active = app.state::<accounts::State>().active();
            create_account_window(app.handle(), &active, !start_locked)?;
            if start_locked {
                lock::lock_now(app.handle());
            }
            accounts::open_others_later(app.handle());
            lock::start_idle_watch(app.handle().clone());
            memory::start_watch(app.handle().clone());
            update::check_later(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            // Fechar a tela de bloqueio não desbloqueia: o app só some na bandeja.
            if window.label() == lock::LOCK_WINDOW {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    if window.app_handle().state::<lock::LockState>().is_locked() {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
                return;
            }
            let Some(id) = accounts::id_for_label(window.label()) else {
                return;
            };
            let app = window.app_handle();
            // Só a conta da frente conta para foco e memória; as outras ficam
            // escondidas no alvo de memória baixo (accounts.rs).
            let active = app.state::<accounts::State>().active() == id;
            match event {
                // Fechar esconde na bandeja para as notificações continuarem.
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = window.hide();
                    if let Some(webview) = app.get_webview_window(window.label()) {
                        if active {
                            memory::set_background(&webview, true);
                        } else {
                            memory::park(&webview);
                        }
                    }
                    if let Err(error) = app.save_window_state(saved_state()) {
                        eprintln!("falha ao salvar o estado da janela: {error}");
                    }
                }
                // O Windows descarta o overlay quando o botão da barra é recriado.
                WindowEvent::Focused(true) if active => {
                    apply_overlay(app);
                    memory::set_focused(app, true);
                }
                WindowEvent::Focused(false) if active => memory::set_focused(app, false),
                // Conta removida (ou app saindo): nada fica esperando resposta
                // de uma página que não existe mais.
                WindowEvent::Destroyed => {
                    prompt::window_gone(app, window.label());
                    downloads::window_gone(app, window.label());
                }
                _ => {}
            }
        })
        .run(tauri::generate_context!())
        .expect("falha ao iniciar o WhatsApp Lite");
}

/// Janela de uma conta. A principal usa o perfil padrão do WebView2; uma
/// extra usa o próprio perfil e só abre o WhatsApp depois de conferir que ele
/// está mesmo separado (accounts.rs).
pub(crate) fn create_account_window(
    app: &AppHandle,
    id: &str,
    visible: bool,
) -> tauri::Result<WebviewWindow> {
    let profile = accounts::profile_for(id);
    let start = if profile.is_some() {
        "about:blank"
    } else {
        origin::WHATSAPP_URL
    };
    let url: Url = start.parse().expect("URL fixa válida");
    let popup_app = app.clone();

    let mut builder =
        WebviewWindowBuilder::new(app, accounts::label_for(id), WebviewUrl::External(url))
            .title(APP_NAME)
            .inner_size(1100.0, 760.0)
            .min_inner_size(500.0, 420.0)
            .center()
            .visible(visible)
            .initialization_script(UPSELL_SCRIPT)
            .initialization_script(ui_script(app))
            // Sem isto o Tauri intercepta arrastar-e-soltar e anexar arquivos falha.
            .disable_drag_drop_handler()
            .zoom_hotkeys_enabled(true)
            .on_navigation(handle_navigation)
            .on_new_window(move |url, features| {
                handle_new_window(&popup_app, url, features, profile)
            })
            .on_document_title_changed(|window, title| {
                set_unread(
                    window.app_handle(),
                    window.label(),
                    unread::parse_unread(&title),
                );
            });
    if let Some(profile) = profile {
        builder = builder.profile_identifier(profile);
    }
    let window = builder.build()?;

    // Registrado antes de o laço de eventos voltar a rodar, ou seja, antes de
    // qualquer pedido de permissão da página poder ser entregue.
    permissions::attach(&window)?;
    memory::tune(&window)?;
    bridge::attach(&window)?;
    downloads::attach(&window)?;
    if profile.is_some() {
        accounts::open_when_isolated(&window, id)?;
    }
    Ok(window)
}

/// O estado inicial vai embutido no script, então a interface já nasce com as
/// preferências certas, sem esperar resposta do host nem expor variável global.
fn ui_script(app: &AppHandle) -> String {
    let mut initial = app.state::<settings::Store>().get().for_page();
    if let Some(map) = initial.as_object_mut() {
        map.insert(
            "appVersion".into(),
            app.package_info().version.to_string().into(),
        );
    }
    format!("{UI_SCRIPT}({initial});")
}

fn open_external(url: &Url) {
    if cfg!(debug_assertions) {
        eprintln!("[link] externo: {}", url.scheme());
    }
    if let Err(error) = tauri_plugin_opener::open_url(url.as_str(), None::<&str>) {
        eprintln!("falha ao abrir link externo: {error}");
    }
}

fn handle_navigation(url: &Url) -> bool {
    match origin::destination(url) {
        Destination::Internal => true,
        Destination::External => {
            open_external(url);
            false
        }
        Destination::Blocked => false,
    }
}

/// Links externos vão para o navegador. Janelas do próprio WhatsApp são criadas
/// com as mesmas regras de navegação e permissão da principal, e no mesmo
/// perfil da conta que as abriu.
fn handle_new_window(
    app: &AppHandle,
    url: Url,
    features: NewWindowFeatures,
    profile: Option<[u8; 16]>,
) -> NewWindowResponse<Wry> {
    match origin::destination(&url) {
        Destination::Internal => match create_popup(app, features, profile) {
            Ok(window) => NewWindowResponse::Create { window },
            Err(error) => {
                eprintln!("falha ao criar janela secundária: {error}");
                NewWindowResponse::Deny
            }
        },
        Destination::External => {
            open_external(&url);
            NewWindowResponse::Deny
        }
        Destination::Blocked => NewWindowResponse::Deny,
    }
}

fn create_popup(
    app: &AppHandle,
    features: NewWindowFeatures,
    profile: Option<[u8; 16]>,
) -> tauri::Result<WebviewWindow> {
    static NEXT_ID: AtomicUsize = AtomicUsize::new(1);
    let label = format!("popup-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
    let blank: Url = "about:blank".parse().expect("URL fixa válida");
    let popup_app = app.clone();

    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::External(blank))
        .window_features(features)
        .title(APP_NAME)
        .disable_drag_drop_handler()
        .on_navigation(handle_navigation)
        .on_new_window(move |url, features| handle_new_window(&popup_app, url, features, profile))
        .on_document_title_changed(|window, title| {
            let _ = window.set_title(&title);
        });
    if let Some(profile) = profile {
        builder = builder.profile_identifier(profile);
    }
    let window = builder.build()?;

    permissions::attach(&window)?;
    permissions::close_with_page(&window)?;
    // Download numa janela secundária pergunta na janela da conta dona dela.
    let host = profile.map_or_else(
        || MAIN_WINDOW.to_string(),
        |p| accounts::label_for(&accounts::id_from_bytes(&p)),
    );
    downloads::attach_popup(&window, &host)?;
    Ok(window)
}

/// Mostra a conta em foco (ou a tela de bloqueio).
pub(crate) fn show_main(app: &AppHandle) {
    if app.state::<lock::LockState>().is_locked() {
        let app = app.clone();
        std::thread::spawn(move || lock::show_lock_window(&app));
        return;
    }
    if let Some(window) = accounts::active_window(app) {
        memory::set_background(&window, false);
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        apply_overlay(app);
    }
}

/// Contagem de uma conta, lida do título da página dela. A bandeja e a barra
/// de tarefas mostram a soma de todas as contas.
fn set_unread(app: &AppHandle, label: &str, count: u32) {
    let Some(id) = accounts::id_for_label(label) else {
        return;
    };
    if !app.state::<accounts::State>().set_unread(id, count) {
        return;
    }
    if cfg!(debug_assertions) {
        eprintln!("[não lidas] {label}: {count}");
    }
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.set_title(&unread::window_title(APP_NAME, count));
    }
    refresh_unread(app);
    accounts::broadcast(app);
}

/// Atualiza a bandeja e o overlay com o total de não lidas.
pub(crate) fn refresh_unread(app: &AppHandle) {
    let count = app.state::<accounts::State>().total_unread();
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let result = tray
            .set_tooltip(Some(unread::tooltip(APP_NAME, count)))
            .and_then(|()| tray.set_icon(tray_icon(app, count)));
        if let Err(error) = result {
            eprintln!("falha ao atualizar a bandeja: {error}");
        }
    }
    apply_overlay(app);
}

fn tray_icon(app: &AppHandle, count: u32) -> Option<Image<'static>> {
    let base = app.default_window_icon()?;
    let (width, height) = (base.width(), base.height());
    let rgba = match count {
        0 => base.rgba().to_vec(),
        n => badge::on_icon(base.rgba(), width, height, n),
    };
    Some(Image::new_owned(rgba, width, height))
}

fn apply_overlay(app: &AppHandle) {
    let Some(window) = accounts::active_window(app) else {
        return;
    };
    let icon = match app.state::<accounts::State>().total_unread() {
        0 => None,
        n => {
            let (rgba, width, height) = badge::overlay(n);
            Some(Image::new_owned(rgba, width, height))
        }
    };
    // Pode falhar com a janela escondida (sem botão na barra); o overlay é
    // reaplicado quando ela volta.
    if let Err(error) = window.set_overlay_icon(icon) {
        if cfg!(debug_assertions) {
            eprintln!("overlay não aplicado: {error}");
        }
    }
}

fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Abrir WhatsApp Lite", true, None::<&str>)?;
    let autostart = CheckMenuItem::with_id(
        app,
        "autostart",
        "Iniciar com o Windows",
        true,
        app.autolaunch().is_enabled().unwrap_or(false),
        None::<&str>,
    )?;
    let lock_now = MenuItem::with_id(app, "lock", "Bloquear agora", true, None::<&str>)?;
    let lock_settings = MenuItem::with_id(
        app,
        "lock-settings",
        "Senha e bloqueio…",
        true,
        None::<&str>,
    )?;
    let updates = MenuItem::with_id(app, "update", "Verificar atualizações", true, None::<&str>)?;
    app.manage(update::TrayItem(updates.clone()));
    let separator = PredefinedMenuItem::separator(app)?;
    let separator2 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Sair", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open,
            &lock_now,
            &separator,
            &lock_settings,
            &autostart,
            &updates,
            &separator2,
            &quit,
        ],
    )?;

    let mut tray = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(APP_NAME)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => show_main(app),
            "lock" => {
                let app = app.clone();
                std::thread::spawn(move || lock::lock_now(&app));
            }
            "lock-settings" => {
                show_main(app);
                let app = app.clone();
                std::thread::spawn(move || lock::open_settings(&app));
            }
            "update" => update::install(app),
            "autostart" => toggle_autostart(app, &autostart),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = tray_icon(app, 0) {
        tray = tray.icon(icon);
    }
    tray.build(app)?;
    Ok(())
}

fn toggle_autostart(app: &AppHandle, item: &CheckMenuItem<Wry>) {
    let manager = app.autolaunch();
    let result = match manager.is_enabled() {
        Ok(true) => manager.disable(),
        Ok(false) => manager.enable(),
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        eprintln!("falha ao alterar o início automático: {error}");
    }
    // A marca do menu reflete o que ficou de fato no registro.
    let _ = item.set_checked(manager.is_enabled().unwrap_or(false));
}

#[cfg(test)]
mod tests {
    use super::UI_SCRIPT;

    /// O script embutido mantém as correções da 1.3.2 que não dão erro
    /// quando somem. Os testes de comportamento da página rodam fora do
    /// cargo (jsdom); aqui fica a trava de que o texto certo foi embutido.
    #[test]
    fn script_da_pagina_mantem_as_correcoes() {
        // Tema: o WhatsApp usa rgba(var(--X-RGB), a), como no brilho da tela
        // de carregamento (WAWebLoadingScreen); sem o par, dois blocos cinza.
        assert!(UI_SCRIPT.contains("${v}-RGB: ${rgbOf(hex)}"));
        assert!(UI_SCRIPT.contains("${v}-rgb: ${rgbOf(hex)}"));
        assert!(UI_SCRIPT.contains("--startup-icon"));
        // Sincronizar: o rótulo nunca é o <title> do ícone.
        assert!(UI_SCRIPT.contains("collect('svg, [aria-hidden=\"true\"], style, script')"));
        // Item do WhatsApp Lite nas Configurações do WhatsApp.
        assert!(UI_SCRIPT.contains("[data-testid=\"li-help\"]"));
        assert!(UI_SCRIPT.contains("[data-testid=\"li-logout\"]"));
        // Conta no QR code avisa o host (a foto gravada sai da barra).
        assert!(UI_SCRIPT.contains("\"accountUnlinked\""));
        assert!(!UI_SCRIPT.contains("innerHTML ="));
        // 1.3.3: perguntas do host em pop-up (camada própria, resposta só
        // com o id do host) e o pop-up/progresso/configuração dos downloads.
        assert!(UI_SCRIPT.contains("if (d.wl === \"ask\") return onAsk(d);"));
        assert!(UI_SCRIPT.contains("if (d.wl === \"askClose\") return onAskClose(d.id);"));
        assert!(UI_SCRIPT.contains("if (d.wl === \"download\") return onDownload(d);"));
        assert!(UI_SCRIPT.contains("send(\"answer\", { id: q.id, choice,"));
        assert!(UI_SCRIPT.contains("send(\"askShown\", { id: q.id });"));
        assert!(UI_SCRIPT.contains(".wl-backdrop.wl-ask { z-index: 2147483002; }"));
        assert!(UI_SCRIPT.contains("send(\"downloadsPickFolder\")"));
        assert!(UI_SCRIPT.contains("\"Perguntar onde salvar cada arquivo\""));
        // Remoção reversível: aviso com "Desfazer" e "Restaurar" da lixeira.
        assert!(UI_SCRIPT.contains("if (d.wl === \"accountRemoved\") return onAccountRemoved(d);"));
        assert!(UI_SCRIPT.contains("send(\"restoreAccount\", { id: d.id })"));
        assert!(UI_SCRIPT.contains("send(\"restoreAccount\", { id: r.id })"));
        // Conta nunca vinculada sai de vez: o host manda "undo": false.
        assert!(UI_SCRIPT.contains("if (d.undo === false) return toast("));
        // "Não perguntar de novo" só manda lembrar botão lembrável.
        assert!(UI_SCRIPT.contains("remember: !!(check && check.checked) && lembra(choice)"));
        // Teclado do pop-up: janela e documento, captura, nada vaza.
        assert!(UI_SCRIPT.contains("for (const target of [window, document]) {"));
        assert!(UI_SCRIPT.contains("target.addEventListener(\"keydown\", onAskKey, true);"));
        assert!(UI_SCRIPT.contains("e.stopImmediatePropagation();"));
        // 1.3.4: a lista de conversas nunca é o id="side" do painel de Ligações.
        assert!(UI_SCRIPT.contains("!el.closest('[data-testid=\"drawer-left\"]')"));
        assert!(!UI_SCRIPT.contains("getElementById(\"side\")"));
    }
}
