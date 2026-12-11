//! Canal entre a página e o host, e persistência do zoom.
//!
//! A página envia um texto JSON `{ wl, data }` com `chrome.webview.postMessage`.
//! Precisa ser texto: o handler do wry, registrado antes deste, falha com
//! objetos, e a falha impede o WebView2 de chamar os handlers seguintes. O IPC
//! do Tauri também recebe o texto, não o reconhece como comando e o ignora.

use tauri::{AppHandle, Manager, Runtime, WebviewWindow, Wry};
use webview2_com::{
    take_pwstr, Microsoft::Web::WebView2::Win32::*, WebMessageReceivedEventHandler,
    ZoomFactorChangedEventHandler,
};
use windows_core::PWSTR;

use crate::{lock, origin, settings, update};

/// Deve ser chamado logo após criar a janela principal, na thread principal.
pub fn attach(window: &WebviewWindow<Wry>) -> tauri::Result<()> {
    let app = window.app_handle().clone();
    window.with_webview(move |platform| {
        // SAFETY: chamadas COM feitas na thread da própria webview.
        if let Err(error) = unsafe { register(&platform.controller(), app) } {
            eprintln!("falha ao registrar o canal com a página: {error}");
        }
    })
}

unsafe fn register(
    controller: &ICoreWebView2Controller,
    app: AppHandle,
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
                handle_message(&app, &json);
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

/// Mensagens que a página pode mandar. Qualquer script da página consegue
/// mandá-las, então nenhuma delas faz algo perigoso: preferências são
/// revalidadas, "lock" só bloqueia e a atualização só instala pacote assinado.
fn handle_message(app: &AppHandle, json: &str) {
    if json.len() > settings::MAX_MESSAGE_LEN {
        return;
    }
    #[derive(serde::Deserialize)]
    struct Kind {
        wl: String,
    }
    let Ok(Kind { wl }) = serde_json::from_str::<Kind>(json) else {
        return;
    };
    match wl.as_str() {
        "settings" => app
            .state::<settings::Store>()
            .update(|current| current.merge_from_page(json)),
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

/// Envia um objeto JSON para a página (recebido em `chrome.webview` "message").
pub fn post_to_page<R: Runtime>(app: &AppHandle<R>, message: serde_json::Value) {
    let Some(window) = app.get_webview_window(crate::MAIN_WINDOW) else {
        return;
    };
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
