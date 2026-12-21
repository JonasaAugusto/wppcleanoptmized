//! Consumo de memória do WebView2: recursos desligados e alvo de memória
//! conforme o uso da janela.
//!
//! O grosso da memória é da própria página (cerca de 450 MB no processo que
//! roda o WhatsApp Web, com 9 web workers, 5 deles do WebAssembly de
//! chamadas) e não cai com flags do Chromium: `--js-flags` com limite do
//! scavenger ou `--optimize-for-size`, `--enable-low-end-device-mode` e a
//! pressão de memória simulada foram medidos e não mudaram o total.
//! `--js-flags=--lite-mode` reduz, mas desliga o WebAssembly e quebraria as
//! chamadas. Por isso o app não define argumentos do navegador (valem os do
//! wry) e o ganho vem de devolver memória ao sistema quando a janela não
//! está em uso:
//!
//! Escondida (bandeja ou bloqueio), a webview fica invisível para o Chromium
//! (menos trabalho de renderização) e com alvo de memória baixo, o que faz o
//! Chromium liberar caches. Visível mas sem foco há algum tempo, só o alvo de
//! memória baixa. Trinta segundos depois de abrir há uma enxugada única, que
//! tira da RAM o que só a carga inicial usou. Scripts e a conexão continuam rodando nos dois casos, então
//! mensagens e chamadas seguem chegando. Não se usa TrySuspend: ele pausaria
//! os timers da página.
//!
//! Com várias contas, tudo isso vale para a conta em foco. As outras ficam
//! "estacionadas" (`park`): escondidas e com alvo baixo o tempo todo, como na
//! bandeja, e continuam recebendo mensagens e chamadas.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, Runtime, WebviewWindow};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows_core::Interface;

/// Sem foco por este tempo, a janela visível passa para o alvo de memória baixo.
const UNFOCUSED_BEFORE_LOW: Duration = Duration::from_secs(60);
const WATCH_INTERVAL: Duration = Duration::from_secs(15);
/// Tempo depois de abrir até a enxugada única da carga inicial.
const STARTUP_TRIM_AFTER: Duration = Duration::from_secs(30);

/// Alvo de memória pedido ao WebView2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Normal,
    Low,
}

/// Decide o alvo de memória. Escondida, sempre baixo. Com janela de chamada
/// aberta, a principal visível fica no normal mesmo sem foco, para não
/// atrapalhar o áudio e o vídeo. Sem foco há tempo suficiente, baixo.
pub fn target(hidden: bool, unfocused_for: Option<Duration>, in_call: bool) -> Target {
    if hidden {
        return Target::Low;
    }
    match unfocused_for {
        Some(time) if !in_call && time >= UNFOCUSED_BEFORE_LOW => Target::Low,
        _ => Target::Normal,
    }
}

/// Situação da janela da conta em foco, para o vigia decidir o alvo.
#[derive(Default)]
pub struct State {
    hidden: AtomicBool,
    low: AtomicBool,
    /// `None` com a janela em foco.
    unfocused_since: Mutex<Option<Instant>>,
}

impl State {
    fn unfocused_for(&self) -> Option<Duration> {
        let since = *self.unfocused_since.lock().ok()?;
        since.map(|at| at.elapsed())
    }
}

/// Desliga o que o app não usa: checagem de reputação (SmartScreen), salvar
/// senhas, preenchimento automático e a prevenção de rastreamento (a página é
/// sempre a do próprio WhatsApp). Runtime antigo sem alguma dessas interfaces
/// só fica sem o ajuste correspondente.
pub fn tune<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    window.with_webview(|platform| {
        // SAFETY: chamadas COM feitas na thread da própria webview.
        let result = unsafe {
            platform.controller().CoreWebView2().and_then(|webview| {
                let settings = webview.Settings()?;
                if let Ok(settings) = settings.cast::<ICoreWebView2Settings4>() {
                    settings.SetIsPasswordAutosaveEnabled(false)?;
                    settings.SetIsGeneralAutofillEnabled(false)?;
                }
                if let Ok(settings) = settings.cast::<ICoreWebView2Settings8>() {
                    settings.SetIsReputationCheckingRequired(false)?;
                }
                if let Ok(webview) = webview.cast::<ICoreWebView2_13>() {
                    if let Ok(profile) = webview.Profile()?.cast::<ICoreWebView2Profile3>() {
                        profile.SetPreferredTrackingPreventionLevel(
                            COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE,
                        )?;
                    }
                }
                Ok(())
            })
        };
        if let Err(error) = result {
            eprintln!("falha ao desligar recursos do WebView2: {error}");
        }
    })
}

/// Esconde ou mostra a webview para o Chromium e ajusta o alvo de memória.
pub fn set_background<R: Runtime>(window: &WebviewWindow<R>, background: bool) {
    let state = window.state::<State>();
    state.hidden.store(background, Ordering::SeqCst);
    state.low.store(background, Ordering::SeqCst);
    if !background {
        // Quem mostra a janela também dá o foco a ela.
        set_focused(window.app_handle(), true);
    }
    let _ = window.with_webview(move |platform| {
        let controller = platform.controller();
        // SAFETY: chamadas COM feitas na thread da própria webview.
        let result = unsafe {
            controller
                .SetIsVisible(!background)
                .and_then(|()| apply(&controller, background))
        };
        if let Err(error) = result {
            eprintln!("falha ao ajustar o modo de segundo plano: {error}");
        }
    });
}

/// Conta fora de foco: escondida para o Chromium e com alvo de memória baixo.
/// Não mexe no estado da conta em foco.
pub fn park<R: Runtime>(window: &WebviewWindow<R>) {
    let _ = window.with_webview(|platform| {
        let controller = platform.controller();
        // SAFETY: chamadas COM feitas na thread da própria webview.
        let result = unsafe {
            controller
                .SetIsVisible(false)
                .and_then(|()| apply(&controller, true))
        };
        if let Err(error) = result {
            eprintln!("falha ao pôr a conta em segundo plano: {error}");
        }
    });
}

unsafe fn apply(controller: &ICoreWebView2Controller, low: bool) -> windows_core::Result<()> {
    unsafe {
        // Runtime antigo sem essa interface: segue sem o alvo de memória.
        if let Ok(webview) = controller.CoreWebView2()?.cast::<ICoreWebView2_19>() {
            webview.SetMemoryUsageTargetLevel(if low {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            })?;
        }
    }
    Ok(())
}

unsafe fn is_playing_audio(controller: &ICoreWebView2Controller) -> bool {
    unsafe {
        let Ok(webview) = controller
            .CoreWebView2()
            .and_then(|webview| webview.cast::<ICoreWebView2_8>())
        else {
            return false;
        };
        let mut playing = windows_core::BOOL::default();
        webview.IsDocumentPlayingAudio(&mut playing).is_ok() && playing.as_bool()
    }
}

/// Registra ganho ou perda de foco da janela da conta em foco. Ao ganhar foco, o
/// alvo volta ao normal na hora, sem esperar o vigia.
pub fn set_focused<R: Runtime>(app: &AppHandle<R>, focused: bool) {
    note_focus(&app.state::<State>(), focused);
    if focused {
        refresh(app);
    }
}

fn note_focus(state: &State, focused: bool) {
    if let Ok(mut since) = state.unfocused_since.lock() {
        match (focused, *since) {
            (true, _) => *since = None,
            (false, None) => *since = Some(Instant::now()),
            (false, Some(_)) => {}
        }
    }
}

/// Aplica o alvo de memória, se mudou.
fn refresh<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<State>();
    let hidden = state.hidden.load(Ordering::SeqCst);
    let in_call = app
        .webview_windows()
        .keys()
        .any(|label| label.starts_with("popup-"));
    let Some(window) = crate::accounts::active_window(app) else {
        return;
    };
    // Os eventos de foco não cobrem tudo: a janela pode nascer sem foco.
    if let Ok(focused) = window.is_focused() {
        note_focus(&state, focused);
    }
    let low = target(hidden, state.unfocused_for(), in_call) == Target::Low;
    if state.low.swap(low, Ordering::SeqCst) != low {
        request(app, &window, low);
    }
}

/// Pede o alvo ao WebView2. Com a janela visível, o alvo baixo não é
/// aplicado enquanto toca áudio (chamada na própria janela, mensagem de voz,
/// vídeo): o estado volta ao normal e o vigia tenta de novo depois.
fn request<R: Runtime>(app: &AppHandle<R>, window: &WebviewWindow<R>, low: bool) {
    let app = app.clone();
    let _ = window.with_webview(move |platform| {
        let controller = platform.controller();
        let state = app.state::<State>();
        // SAFETY: chamadas COM feitas na thread da própria webview.
        let result = unsafe {
            if low && !state.hidden.load(Ordering::SeqCst) && is_playing_audio(&controller) {
                state.low.store(false, Ordering::SeqCst);
                return;
            }
            apply(&controller, low)
        };
        if let Err(error) = result {
            eprintln!("falha ao ajustar o alvo de memória: {error}");
        }
    });
}

/// Enxugada única depois de abrir: a carga inicial do WhatsApp Web deixa
/// centenas de MB que não voltam a ser usados. O alvo baixo devolve essa
/// memória ao sistema, e a próxima passada do vigia restaura o normal se a
/// janela estiver em uso; só o que a página realmente usa volta para a RAM.
fn startup_trim<R: Runtime>(app: &AppHandle<R>) {
    let in_call = app
        .webview_windows()
        .keys()
        .any(|label| label.starts_with("popup-"));
    let Some(window) = crate::accounts::active_window(app) else {
        return;
    };
    // Já está no alvo baixo (escondida) ou há chamada: nada a fazer.
    if in_call || app.state::<State>().low.swap(true, Ordering::SeqCst) {
        return;
    }
    request(app, &window, true);
}

/// Enxuga uma vez depois da carga inicial e passa a conferir a cada 15 s se
/// a janela visível está sem foco há tempo suficiente.
pub fn start_watch<R: Runtime>(app: AppHandle<R>) {
    std::thread::spawn(move || {
        std::thread::sleep(STARTUP_TRIM_AFTER);
        startup_trim(&app);
        loop {
            std::thread::sleep(WATCH_INTERVAL);
            refresh(&app);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alvo_de_memoria() {
        let pouco = Some(UNFOCUSED_BEFORE_LOW - Duration::from_secs(1));
        let muito = Some(UNFOCUSED_BEFORE_LOW);
        // Escondida: sempre baixo, mesmo em chamada.
        assert_eq!(target(true, None, false), Target::Low);
        assert_eq!(target(true, None, true), Target::Low);
        // Visível: normal com foco ou recém sem foco.
        assert_eq!(target(false, None, false), Target::Normal);
        assert_eq!(target(false, pouco, false), Target::Normal);
        // Sem foco há tempo suficiente: baixo, menos durante chamada.
        assert_eq!(target(false, muito, false), Target::Low);
        assert_eq!(target(false, muito, true), Target::Normal);
    }
}
