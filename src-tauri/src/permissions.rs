//! Permissões do WebView2.
//!
//! Câmera, microfone e notificações são liberados sem prompt apenas quando quem
//! pede é a origem exata `https://web.whatsapp.com`. Para qualquer outro tipo ou
//! origem o handler não define estado nenhum, e vale o padrão do WebView2.
//!
//! O handler próprio existe porque o `on_permission_request` do Tauri informa o
//! tipo da permissão, mas não a origem que pediu.

use tauri::{Runtime, WebviewWindow};
use webview2_com::{
    take_pwstr, Microsoft::Web::WebView2::Win32::*, PermissionRequestedEventHandler,
    WindowCloseRequestedEventHandler,
};
use windows_core::PWSTR;

use crate::origin;

fn is_grantable(kind: COREWEBVIEW2_PERMISSION_KIND) -> bool {
    [
        COREWEBVIEW2_PERMISSION_KIND_CAMERA,
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS,
    ]
    .contains(&kind)
}

/// Deve ser chamado logo após criar a janela, ainda na thread principal.
pub fn attach<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    window.with_webview(|platform| {
        // SAFETY: chamadas COM feitas na thread da própria webview.
        if let Err(error) = unsafe { register(&platform.controller()) } {
            eprintln!("falha ao registrar o handler de permissões: {error}");
        }
    })
}

unsafe fn register(controller: &ICoreWebView2Controller) -> windows_core::Result<()> {
    unsafe {
        let webview = controller.CoreWebView2()?;
        let mut token = 0i64;
        webview.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };

                let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                args.PermissionKind(&mut kind)?;

                let mut uri = PWSTR::null();
                args.Uri(&mut uri)?;
                let uri = take_pwstr(uri);

                let allow = is_grantable(kind) && origin::is_whatsapp(&uri);
                if allow {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)?;
                }
                if cfg!(debug_assertions) {
                    let decision = if allow { "liberado" } else { "padrão" };
                    eprintln!("[permissão] tipo {} de {uri}: {decision}", kind.0);
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

/// Em janelas secundárias, `window.close()` precisa fechar a janela inteira: o
/// handler do wry destrói só o conteúdo e deixaria uma moldura vazia.
pub fn close_with_page<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    let target = window.clone();
    window.with_webview(move |platform| {
        // SAFETY: chamadas COM feitas na thread da própria webview.
        let result = unsafe {
            platform.controller().CoreWebView2().and_then(|webview| {
                let mut token = 0i64;
                webview.add_WindowCloseRequested(
                    &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                        let _ = target.close();
                        Ok(())
                    })),
                    &mut token,
                )
            })
        };
        if let Err(error) = result {
            eprintln!("falha ao registrar o fechamento da janela: {error}");
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_camera_microfone_e_notificacoes() {
        assert!(is_grantable(COREWEBVIEW2_PERMISSION_KIND_CAMERA));
        assert!(is_grantable(COREWEBVIEW2_PERMISSION_KIND_MICROPHONE));
        assert!(is_grantable(COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS));
        assert!(!is_grantable(COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION));
        assert!(!is_grantable(COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ));
        assert!(!is_grantable(
            COREWEBVIEW2_PERMISSION_KIND_UNKNOWN_PERMISSION
        ));
    }
}
