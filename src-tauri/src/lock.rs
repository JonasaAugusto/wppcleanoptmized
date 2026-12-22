//! Bloqueio com senha.
//!
//! A senha é verificada só aqui, no host: a página do WhatsApp nunca recebe a
//! senha nem o hash, e não tem como desbloquear. Enquanto bloqueado, as janelas
//! de todas as contas ficam escondidas e só a janela local `lock` (HTML do
//! próprio app, em `ui/lock.html`) aparece. Os comandos abaixo só respondem a
//! essa janela.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::Win32::Security::Cryptography::{
    BCryptDeriveKeyPBKDF2, BCryptGenRandom, BCRYPT_HMAC_SHA256_ALG_HANDLE,
    BCRYPT_USE_SYSTEM_PREFERRED_RNG,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

use crate::settings::{Lock, Store, IDLE_MAX_MINUTES};

pub const LOCK_WINDOW: &str = "lock";
/// Recomendação da OWASP para PBKDF2-HMAC-SHA256.
const ITERATIONS: u32 = 600_000;
const MIN_PASSWORD_LEN: usize = 4;
const MAX_PASSWORD_LEN: usize = 256;

#[derive(Default)]
pub struct LockState(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    locked: bool,
    failures: u32,
    retry_at: Option<Instant>,
}

impl LockState {
    pub fn is_locked(&self) -> bool {
        self.0.lock().map(|s| s.locked).unwrap_or(false)
    }
}

// ------------------------------------------------------------------ cripto

pub(crate) fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    // SAFETY: buffer válido; o RNG do sistema não precisa de handle.
    let status = unsafe { BCryptGenRandom(None, &mut buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(status.is_ok(), "BCryptGenRandom falhou: {status:?}");
    buf
}

fn derive(password: &str, salt: &[u8], iterations: u32) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    // SAFETY: buffers válidos; o pseudo-handle HMAC-SHA256 dispensa abertura.
    let status = unsafe {
        BCryptDeriveKeyPBKDF2(
            BCRYPT_HMAC_SHA256_ALG_HANDLE,
            Some(password.as_bytes()),
            Some(salt),
            u64::from(iterations),
            &mut out,
            0,
        )
    };
    status.is_ok().then_some(out)
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// Comparação em tempo constante.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn hash_new(password: &str) -> Option<Lock> {
    let salt = random_bytes::<16>();
    let hash = derive(password, &salt, ITERATIONS)?;
    Some(Lock {
        hash: to_hex(&hash),
        salt: to_hex(&salt),
        iterations: ITERATIONS,
        ..Lock::default()
    })
}

pub fn verify(lock: &Lock, password: &str) -> bool {
    if !lock.has_password() {
        return false;
    }
    let (Some(salt), Some(expected)) = (from_hex(&lock.salt), from_hex(&lock.hash)) else {
        return false;
    };
    derive(password, &salt, lock.iterations).is_some_and(|got| same(&got, &expected))
}

/// Espera depois de errar: nada nas 3 primeiras, depois 2, 4, 8... até 5 min.
fn backoff(failures: u32) -> Duration {
    if failures < 3 {
        return Duration::ZERO;
    }
    Duration::from_secs((1u64 << (failures - 2).min(9)).min(300))
}

// ------------------------------------------------------------------ janela

fn lock_window<R: Runtime>(app: &AppHandle<R>, mode: &str) -> tauri::Result<WebviewWindow<R>> {
    if let Some(window) = app.get_webview_window(LOCK_WINDOW) {
        window.eval(format!("window.wlSetMode && window.wlSetMode({mode:?})"))?;
        return Ok(window);
    }
    WebviewWindowBuilder::new(app, LOCK_WINDOW, WebviewUrl::App("lock.html".into()))
        .initialization_script(format!("window.wlInitialMode = {mode:?};"))
        .title("WhatsApp Lite")
        .inner_size(400.0, 520.0)
        .resizable(false)
        .maximizable(false)
        .minimizable(true)
        .center()
        .build()
}

fn show<R: Runtime>(window: &WebviewWindow<R>) {
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// Bloqueia, se houver senha. Sem senha, abre a tela de configurar.
/// Pop-ups do host abertos valem a escolha segura (nenhuma sessão é apagada)
/// e downloads esperando resposta são cancelados.
pub fn lock_now(app: &AppHandle) {
    let has_password = app.state::<Store>().get().lock.has_password();
    if !has_password {
        open_settings(app);
        return;
    }
    if let Ok(mut s) = app.state::<LockState>().0.lock() {
        s.locked = true;
    }
    crate::prompt::cancel_all(app);
    crate::downloads::lock_all(app);
    for window in crate::accounts::windows(app) {
        let _ = window.hide();
    }
    if let Some(active) = crate::accounts::active_window(app) {
        crate::memory::set_background(&active, true);
    }
    match lock_window(app, "lock") {
        Ok(window) => show(&window),
        Err(error) => eprintln!("falha ao abrir a tela de bloqueio: {error}"),
    }
}

/// Tela de senha e opções de bloqueio. Só com o app desbloqueado.
pub fn open_settings<R: Runtime>(app: &AppHandle<R>) {
    if app.state::<LockState>().is_locked() {
        return;
    }
    match lock_window(app, "setup") {
        Ok(window) => show(&window),
        Err(error) => eprintln!("falha ao abrir as opções de bloqueio: {error}"),
    }
}

/// Mostra a tela de bloqueio (quando a janela de uma conta for pedida bloqueada).
pub fn show_lock_window<R: Runtime>(app: &AppHandle<R>) {
    if let Ok(window) = lock_window(app, "lock") {
        show(&window);
    }
}

// ---------------------------------------------------------------- comandos

fn from_lock_window<R: Runtime>(window: &WebviewWindow<R>) -> Result<(), String> {
    if window.label() == LOCK_WINDOW {
        Ok(())
    } else {
        Err("não permitido".into())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockInfo {
    locked: bool,
    has_password: bool,
    on_start: bool,
    idle_minutes: u16,
    retry_in_secs: u64,
}

#[tauri::command]
pub fn lock_info<R: Runtime>(window: WebviewWindow<R>) -> Result<LockInfo, String> {
    from_lock_window(&window)?;
    let app = window.app_handle();
    let lock = app.state::<Store>().get().lock;
    let state = app.state::<LockState>();
    let s = state.0.lock().map_err(|_| "erro interno")?;
    Ok(LockInfo {
        locked: s.locked,
        has_password: lock.has_password(),
        on_start: lock.on_start,
        idle_minutes: lock.idle_minutes,
        retry_in_secs: s.retry_at.filter(|t| *t > Instant::now()).map_or(0, |t| {
            t.saturating_duration_since(Instant::now()).as_secs() + 1
        }),
    })
}

#[tauri::command]
pub async fn unlock<R: Runtime>(window: WebviewWindow<R>, password: String) -> Result<(), String> {
    from_lock_window(&window)?;
    let app = window.app_handle().clone();
    {
        let state = app.state::<LockState>();
        let s = state.0.lock().map_err(|_| "erro interno")?;
        if let Some(at) = s.retry_at.filter(|t| *t > Instant::now()) {
            let secs = at.saturating_duration_since(Instant::now()).as_secs() + 1;
            return Err(format!("Aguarde {secs} s para tentar de novo."));
        }
    }
    let lock = app.state::<Store>().get().lock;
    let ok = password.len() <= MAX_PASSWORD_LEN && verify(&lock, &password);

    let state = app.state::<LockState>();
    let mut s = state.0.lock().map_err(|_| "erro interno")?;
    if !ok {
        s.failures += 1;
        let wait = backoff(s.failures);
        s.retry_at = (!wait.is_zero()).then(|| Instant::now() + wait);
        return Err(if wait.is_zero() {
            "Senha incorreta.".into()
        } else {
            format!("Senha incorreta. Aguarde {} s.", wait.as_secs())
        });
    }
    *s = Inner::default();
    drop(s);

    if let Some(active) = crate::accounts::active_window(&app) {
        crate::memory::set_background(&active, false);
        show(&active);
    }
    let _ = window.close();
    Ok(())
}

/// Define, troca ou remove (`new_password` vazio) a senha. Se já houver senha,
/// a atual é exigida.
#[tauri::command]
pub async fn set_password<R: Runtime>(
    window: WebviewWindow<R>,
    current: String,
    new_password: String,
) -> Result<(), String> {
    from_lock_window(&window)?;
    let app = window.app_handle();
    if app.state::<LockState>().is_locked() {
        return Err("Desbloqueie primeiro.".into());
    }
    let lock = app.state::<Store>().get().lock;
    if lock.has_password() && !verify(&lock, &current) {
        return Err("A senha atual está incorreta.".into());
    }
    let next = if new_password.is_empty() {
        Lock {
            on_start: false,
            idle_minutes: 0,
            ..Lock::default()
        }
    } else {
        let len = new_password.chars().count();
        if !(MIN_PASSWORD_LEN..=MAX_PASSWORD_LEN).contains(&len) {
            return Err(format!("Use pelo menos {MIN_PASSWORD_LEN} caracteres."));
        }
        let mut next = hash_new(&new_password).ok_or("falha ao gerar o hash")?;
        next.on_start = lock.on_start;
        next.idle_minutes = lock.idle_minutes;
        next
    };
    app.state::<Store>().update(|s| {
        let mut n = s.clone();
        n.lock = next;
        Some(n)
    });
    Ok(())
}

#[tauri::command]
pub fn set_lock_options<R: Runtime>(
    window: WebviewWindow<R>,
    on_start: bool,
    idle_minutes: u16,
) -> Result<(), String> {
    from_lock_window(&window)?;
    let app = window.app_handle();
    if app.state::<LockState>().is_locked() {
        return Err("Desbloqueie primeiro.".into());
    }
    app.state::<Store>().update(|s| {
        let mut n = s.clone();
        n.lock.on_start = on_start;
        n.lock.idle_minutes = idle_minutes.min(IDLE_MAX_MINUTES);
        Some(n)
    });
    Ok(())
}

#[tauri::command]
pub fn close_lock_settings<R: Runtime>(window: WebviewWindow<R>) -> Result<(), String> {
    from_lock_window(&window)?;
    if !window.app_handle().state::<LockState>().is_locked() {
        let _ = window.close();
    }
    Ok(())
}

// ------------------------------------------------------------ inatividade

fn idle_time() -> Duration {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: estrutura válida com cbSize preenchido.
    if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        return Duration::ZERO;
    }
    // SAFETY: sem argumentos. Os dois contadores dão a volta juntos (u32).
    let now = unsafe { GetTickCount() };
    Duration::from_millis(u64::from(now.wrapping_sub(info.dwTime)))
}

/// Verifica a cada 15 s. Não bloqueia com janela de chamada aberta.
pub fn start_idle_watch(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(15));
        let lock = app.state::<Store>().get().lock;
        if lock.idle_minutes == 0 || !lock.has_password() || app.state::<LockState>().is_locked() {
            continue;
        }
        let in_call = app
            .webview_windows()
            .keys()
            .any(|label| label.starts_with("popup-"));
        if in_call || idle_time() < Duration::from_secs(u64::from(lock.idle_minutes) * 60) {
            continue;
        }
        lock_now(&app);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_e_verificacao() {
        let lock = hash_new("segredo").unwrap();
        assert_eq!(lock.hash.len(), 64);
        assert_eq!(lock.salt.len(), 32);
        assert!(verify(&lock, "segredo"));
        assert!(!verify(&lock, "Segredo"));
        assert!(!verify(&lock, ""));
        assert!(!verify(&Lock::default(), ""));
        // Sal novo a cada vez.
        assert_ne!(hash_new("segredo").unwrap().salt, lock.salt);
    }

    #[test]
    fn espera_cresce_e_tem_teto() {
        assert_eq!(backoff(1), Duration::ZERO);
        assert_eq!(backoff(2), Duration::ZERO);
        assert_eq!(backoff(3), Duration::from_secs(2));
        assert_eq!(backoff(4), Duration::from_secs(4));
        assert_eq!(backoff(50), Duration::from_secs(300));
    }

    #[test]
    fn hex_ida_e_volta() {
        assert_eq!(
            from_hex(&to_hex(&[0, 1, 254, 255])).unwrap(),
            vec![0, 1, 254, 255]
        );
        assert!(from_hex("abc").is_none());
        assert!(from_hex("zz").is_none());
        assert!(same(b"abc", b"abc") && !same(b"abc", b"abd") && !same(b"ab", b"abc"));
    }
}
