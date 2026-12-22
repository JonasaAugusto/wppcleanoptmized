//! Canal entre a página e o host, e persistência do zoom. Cada conta tem a
//! sua janela, e o host sabe de qual delas veio cada mensagem.
//!
//! A página envia um texto JSON `{ wl, data }` com `chrome.webview.postMessage`.
//! Precisa ser texto: o handler do wry, registrado antes deste, falha com
//! objetos, e a falha impede o WebView2 de chamar os handlers seguintes. O IPC
//! do Tauri também recebe o texto, não o reconhece como comando e o ignora.

use serde_json::json;
use tauri::{AppHandle, Manager, Runtime, WebviewWindow, Wry};
use webview2_com::{
    take_pwstr, ContentLoadingEventHandler, Microsoft::Web::WebView2::Win32::*,
    WebMessageReceivedEventHandler, ZoomFactorChangedEventHandler,
};
use windows_core::PWSTR;

use crate::{accounts, downloads, lock, origin, prompt, settings, sync, update};

/// Deve ser chamado logo após criar a janela de uma conta, na thread principal.
pub fn attach(window: &WebviewWindow<Wry>) -> tauri::Result<()> {
    let app = window.app_handle().clone();
    let label = window.label().to_string();
    window.with_webview(move |platform| {
        // SAFETY: chamadas COM feitas na thread da própria webview.
        if let Err(error) = unsafe { register(&platform.controller(), app, label) } {
            eprintln!("falha ao registrar o canal com a página: {error}");
        }
    })
}

unsafe fn register(
    controller: &ICoreWebView2Controller,
    app: AppHandle,
    label: String,
) -> windows_core::Result<()> {
    unsafe {
        let zoom = app.state::<settings::Store>().get().zoom;
        controller.SetZoomFactor(zoom)?;

        let zoom_app = app.clone();
        let mut token = 0i64;
        controller.add_ZoomFactorChanged(
            &ZoomFactorChangedEventHandler::create(Box::new(move |sender, _| {
                let Some(sender) = sender else { return Ok(()) };
                let mut factor = 1.0;
                sender.ZoomFactor(&mut factor)?;
                zoom_app.state::<settings::Store>().update(|current| {
                    let mut next = current.clone();
                    next.zoom = factor;
                    Some(next.sanitized())
                });
                Ok(())
            })),
            &mut token,
        )?;

        let webview = controller.CoreWebView2()?;
        // Recarregar ou navegar leva junto o pop-up do host que estava na
        // página; ele volta quando a página nova avisar "ready". Só conta
        // quando um documento novo começa a carregar (ContentLoading vem
        // antes de qualquer script dele): NavigationStarting também chega
        // para navegações que o wry cancela (links externos, bloqueados) e
        // para as que viram download, e nesses casos a página continua a
        // mesma, com o pop-up na tela.
        let (nav_app, nav_label) = (app.clone(), label.clone());
        webview.add_ContentLoading(
            &ContentLoadingEventHandler::create(Box::new(move |_, _| {
                prompt::page_gone(&nav_app, &nav_label);
                Ok(())
            })),
            &mut token,
        )?;
        webview.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut source = PWSTR::null();
                args.Source(&mut source)?;
                if !origin::is_whatsapp(&take_pwstr(source)) {
                    return Ok(());
                }

                let mut json = PWSTR::null();
                if args.TryGetWebMessageAsString(&mut json).is_err() {
                    return Ok(());
                }
                let json = take_pwstr(json);
                handle_message(&app, &label, &json);
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

/// Mensagens que a página pode mandar. Qualquer script da página consegue
/// mandá-las, então nenhuma delas faz algo perigoso sozinha: preferências são
/// revalidadas, "lock" só bloqueia, a atualização só instala pacote assinado,
/// "sync" só recarrega a própria conta e "removeAccount" só abre o pop-up de
/// confirmação (um por conta de cada vez). "answer" só vale para uma
/// pergunta que o host fez a esta janela, com uma das escolhas oferecidas,
/// uma vez (veja `ask`). Um script consegue responder esse pop-up como se
/// fosse o usuário, e o host não tem como distinguir; por isso o efeito é
/// limitado: remover conta põe a conta na lixeira (sessão intacta,
/// "Desfazer" e "Restaurar" por 7 dias). A lixeira não tem teto por
/// quantidade, então nem mensagens repetidas (contas novas criadas com
/// "addAccount" e removidas) tiram dela uma conta: só o prazo tira. Conta
/// nunca vinculada não entra na lixeira (sai de vez; não tem sessão), e
/// "restoreAccount" só devolve uma conta de lá. Nos downloads a
/// página devolve só a ação: caminho, nome e pasta são do host; "Abrir" só
/// existe para tipos da lista branca e nunca fica lembrado, e
/// "Abrir"/"Mostrar na pasta" do aviso final só valem para um arquivo que o
/// host baixou nesta janela (pelo id dele), com atividade recente na janela
/// e sem repetição rápida. A pasta padrão só muda pelo seletor de pasta do
/// Windows. "accountBack" só apaga sem perguntar a conta da própria janela
/// (nunca um id vindo da página), e só se ela for extra e nunca tiver sido
/// vinculada; "accountLinked" só tira essa marca e "accountUnlinked" só
/// apaga a foto gravada da conta da própria janela.
fn handle_message(app: &AppHandle, label: &str, json: &str) {
    if json.len() > settings::MAX_MESSAGE_LEN {
        return;
    }
    #[derive(serde::Deserialize)]
    struct Message {
        wl: String,
        #[serde(default)]
        id: String,
        #[serde(default)]
        photo: String,
        #[serde(default)]
        on: bool,
        #[serde(default)]
        choice: String,
        #[serde(default)]
        remember: bool,
    }
    let Ok(Message {
        wl,
        id,
        photo,
        on,
        choice,
        remember,
    }) = serde_json::from_str::<Message>(json)
    else {
        return;
    };
    // Trocar, abrir e remover contas criam ou fecham janelas: de outra thread,
    // pelo mesmo motivo do bloqueio abaixo.
    let spawn = |task: fn(&AppHandle, &str), arg: String| {
        let handle = app.clone();
        std::thread::spawn(move || task(&handle, &arg));
    };
    match wl.as_str() {
        "settings" => {
            app.state::<settings::Store>()
                .update(|current| current.merge_from_page(json));
            let data = app.state::<settings::Store>().get().for_page();
            broadcast_except(app, label, json!({ "wl": "settings", "data": data }));
        }
        "ready" => page_ready(app, label),
        "presenting" => {
            app.state::<accounts::State>().set_presenting(on);
            broadcast_except(app, label, json!({ "wl": "presenting", "on": on }));
        }
        "accountPhoto" => accounts::set_photo(app, label, &photo),
        "addAccount" => spawn(|app, _| accounts::add(app), String::new()),
        "switchAccount" => spawn(accounts::switch_to, id),
        // O pop-up de confirmação aparece na janela que pediu.
        "removeAccount" => {
            let (handle, from) = (app.clone(), label.to_string());
            std::thread::spawn(move || accounts::remove(&handle, &id, &from));
        }
        // "Desfazer" do aviso de remoção ou "Restaurar" nas Configurações.
        "restoreAccount" => {
            let (handle, from) = (app.clone(), label.to_string());
            std::thread::spawn(move || accounts::restore(&handle, &id, &from));
        }
        "answer" => prompt::answer(app, label, &id, &choice, remember),
        "askShown" => prompt::shown(app, label, &id),
        "downloadOpen" => downloads::open(app, label, &id),
        "downloadShow" => downloads::show(app, label, &id),
        "downloadRetry" => downloads::retry(app, label, &id),
        "downloadsPickFolder" => downloads::pick_folder(app, label),
        "downloadsResetFolder" => downloads::reset_folder(app, label),
        // "Voltar" na tela do QR code: a conta é a da janela que pediu.
        "accountBack" => {
            if let Some(own) = accounts::id_for_label(label) {
                spawn(accounts::go_back, own.to_string());
            }
        }
        "accountLinked" => accounts::mark_linked(app, label),
        // Conta no QR code: só a foto gravada da própria janela sai.
        "accountUnlinked" => accounts::mark_unlinked(app, label),
        // Clique numa notificação: traz a conta que a mostrou.
        "focus" => {
            if let Some(own) = accounts::id_for_label(label) {
                spawn(accounts::switch_to, own.to_string());
            }
        }
        "sync" => sync::start(app, label),
        // Criar janela a partir da thread principal deixa a webview nova em
        // branco no Windows; de outra thread o Tauri despacha e ela carrega.
        "lock" => {
            let handle = app.clone();
            std::thread::spawn(move || lock::lock_now(&handle));
        }
        "lockSettings" => {
            let handle = app.clone();
            std::thread::spawn(move || lock::open_settings(&handle));
        }
        "checkUpdate" => update::check(app, true),
        "installUpdate" => update::install(app),
        _ => {}
    }
}

/// A página (re)carregou: recebe o estado atual, que pode ter mudado depois
/// de o script ser embutido na janela.
fn page_ready(app: &AppHandle, label: &str) {
    let Some(window) = app.get_webview_window(label) else {
        return;
    };
    let data = app.state::<settings::Store>().get().for_page();
    post_to(&window, json!({ "wl": "settings", "data": data }));
    let on = app.state::<accounts::State>().presenting();
    post_to(&window, json!({ "wl": "presenting", "on": on }));
    accounts::post_list(&window);
    update::post_state(app, &window);
    if sync::finished(app, label) {
        post_to(&window, json!({ "wl": "sync", "state": "reloaded" }));
    }
    // Pergunta do host que esperava esta página (ou que sumiu ao recarregar).
    prompt::page_ready(app, label);
}

/// Envia as preferências atuais a todas as contas (mudança feita pelo host).
pub fn broadcast_settings(app: &AppHandle) {
    let data = app.state::<settings::Store>().get().for_page();
    for window in accounts::windows(app) {
        post_to(&window, json!({ "wl": "settings", "data": data }));
    }
}

/// Envia às outras contas (tema, desfoque e sons valem para todas).
fn broadcast_except(app: &AppHandle, label: &str, message: serde_json::Value) {
    for window in accounts::windows(app) {
        if window.label() != label {
            post_to(&window, message.clone());
        }
    }
}

/// Envia um objeto JSON para a página de uma janela (recebido em
/// `chrome.webview` "message").
pub fn post_to<R: Runtime>(window: &WebviewWindow<R>, message: serde_json::Value) {
    let text = message.to_string();
    let _ = window.with_webview(move |platform| {
        let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        // SAFETY: chamada COM na thread da webview; o buffer vive até o fim.
        let result = unsafe {
            platform.controller().CoreWebView2().and_then(|webview| {
                webview.PostWebMessageAsJson(windows_core::PCWSTR(wide.as_ptr()))
            })
        };
        if let Err(error) = result {
            eprintln!("falha ao enviar mensagem à página: {error}");
        }
    });
}
