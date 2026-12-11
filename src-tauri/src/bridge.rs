//! Canal entre a página e o host, e persistência do zoom.
//!
//! A página envia um texto JSON `{ wl, data }` com `chrome.webview.postMessage`.
//! Precisa ser texto: o handler do wry, registrado antes deste, falha com
//! objetos, e a falha impede o WebView2 de chamar os handlers seguintes. O IPC
//! do Tauri também recebe o texto, não o reconhece como comando e o ignora.

use tauri::{AppHandle, Manager, Runtime, WebviewWindow};
use webview2_com::{
    take_pwstr, Microsoft::Web::WebView2::Win32::*, WebMessageReceivedEventHandler,
    ZoomFactorChangedEventHandler,
};
use windows_core::PWSTR;

use crate::{origin, settings};

/// Deve ser chamado logo após criar a janela principal, na thread principal.
pub fn attach<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    let app = window.app_handle().clone();
    window.with_webview(move |platform| {
        // SAFETY: chamadas COM feitas na thread da própria webview.
        if let Err(error) = unsafe { register(&platform.controller(), app) } {
            eprintln!("falha ao registrar o canal com a página: {error}");
        }
    })
}

unsafe fn register<R: Runtime>(
    controller: &ICoreWebView2Controller,
    app: AppHandle<R>,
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
                app.state::<settings::Store>()
                    .update(|current| current.merge_from_page(&json));
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}
