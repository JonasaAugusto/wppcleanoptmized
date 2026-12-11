//! Menos memória com a janela escondida (bandeja ou bloqueio).
//!
//! Escondida, a webview fica invisível para o Chromium (menos trabalho de
//! renderização) e com alvo de memória baixo, o que faz o Chromium liberar
//! caches. Scripts e a conexão continuam rodando, então mensagens e chamadas
//! seguem chegando. Não se usa TrySuspend: ele pausaria os timers da página.

use tauri::{Runtime, WebviewWindow};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows_core::Interface;

pub fn set_background<R: Runtime>(window: &WebviewWindow<R>, background: bool) {
    let _ = window.with_webview(move |platform| {
        let controller = platform.controller();
        // SAFETY: chamadas COM feitas na thread da própria webview.
        let result = unsafe {
            controller.SetIsVisible(!background).and_then(|()| {
                let webview = controller.CoreWebView2()?;
                // Runtime antigo sem essa interface: segue só com a visibilidade.
                if let Ok(webview) = webview.cast::<ICoreWebView2_19>() {
                    webview.SetMemoryUsageTargetLevel(if background {
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                    } else {
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                    })?;
                }
                Ok(())
            })
        };
        if let Err(error) = result {
            eprintln!("falha ao ajustar o modo de segundo plano: {error}");
        }
    });
}
