//! Preferências do app, gravadas em `settings.json` na pasta de configuração.
//!
//! A página remota pode propor mudanças (tema, blur, barra lateral) pelo canal
//! `chrome.webview.postMessage`. Como qualquer script da página consegue usar o
//! mesmo canal, tudo o que chega é revalidado aqui: chaves fora da lista são
//! descartadas, cores só passam no formato `#rrggbb` e números são limitados.
//! O zoom e o bloqueio (senha) nunca vêm da página: só o host os altera, e o
//! bloqueio nem é enviado a ela.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// Áreas do tema que podem receber cor própria. A página conhece a mesma lista.
pub const THEME_SLOTS: &[&str] = &[
    "appBg",
    "chatBg",
    "navBar",
    "elevated",
    "composer",
    "incoming",
    "outgoing",
    "text",
    "textMuted",
    "accent",
    "readTicks",
];

pub const ZOOM_MIN: f64 = 0.25;
pub const ZOOM_MAX: f64 = 5.0;
pub const SIDEBAR_MIN: u16 = 200;
pub const SIDEBAR_MAX: u16 = 2000;
pub const IDLE_MAX_MINUTES: u16 = 240;
const BLUR_MIN: u8 = 2;
const BLUR_MAX: u8 = 24;
/// Limite do JSON aceito da página. Um objeto válido completo tem menos de 1 KB.
pub const MAX_MESSAGE_LEN: usize = 8 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub zoom: f64,
    /// Largura da lista de conversas em px; 0 deixa a do WhatsApp.
    pub sidebar_width: u16,
    /// Largura usada com a janela maximizada; 0 deixa a do WhatsApp.
    pub sidebar_width_max: u16,
    pub theme: Theme,
    pub blur: Blur,
    pub sound: Sound,
    pub lock: Lock,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Sound {
    /// Toques de mensagem recebida e enviada.
    pub mute_messages: bool,
    /// Toque de chamada recebida. O áudio da chamada em si nunca é afetado.
    pub mute_ringtone: bool,
}

/// Senha guardada só como PBKDF2-SHA256 (hex). Vazio = sem senha.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Lock {
    pub hash: String,
    pub salt: String,
    pub iterations: u32,
    pub on_start: bool,
    /// Bloqueia após este tempo sem uso do computador; 0 desliga.
    pub idle_minutes: u16,
}

impl Lock {
    pub fn has_password(&self) -> bool {
        !self.hash.is_empty() && !self.salt.is_empty() && self.iterations > 0
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Theme {
    pub enabled: bool,
    pub colors: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Blur {
    /// Interruptor geral (atalho Ctrl+Shift+X). Os três itens abaixo se somam.
    pub enabled: bool,
    pub names: bool,
    pub messages: bool,
    pub photos: bool,
    pub intensity: u8,
    pub reveal_on_hover: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            sidebar_width: 0,
            sidebar_width_max: 0,
            theme: Theme::default(),
            blur: Blur::default(),
            sound: Sound::default(),
            lock: Lock::default(),
        }
    }
}

impl Default for Blur {
    fn default() -> Self {
        Self {
            enabled: true,
            names: false,
            messages: false,
            photos: false,
            intensity: 8,
            reveal_on_hover: true,
        }
    }
}

fn is_hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn clamp_width(width: u16) -> u16 {
    if width == 0 {
        0
    } else {
        width.clamp(SIDEBAR_MIN, SIDEBAR_MAX)
    }
}

fn is_hex_color(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

impl Settings {
    /// Garante que todo valor esteja dentro do permitido.
    pub fn sanitized(mut self) -> Self {
        self.zoom = if self.zoom.is_finite() {
            self.zoom.clamp(ZOOM_MIN, ZOOM_MAX)
        } else {
            1.0
        };
        self.theme
            .colors
            .retain(|key, value| THEME_SLOTS.contains(&key.as_str()) && is_hex_color(value));
        for value in self.theme.colors.values_mut() {
            value.make_ascii_lowercase();
        }
        self.blur.intensity = self.blur.intensity.clamp(BLUR_MIN, BLUR_MAX);
        self.sidebar_width = clamp_width(self.sidebar_width);
        self.sidebar_width_max = clamp_width(self.sidebar_width_max);
        self.lock.idle_minutes = self.lock.idle_minutes.min(IDLE_MAX_MINUTES);
        if !(is_hex(&self.lock.hash, 64) && is_hex(&self.lock.salt, 32)) {
            let keep = (self.lock.on_start, self.lock.idle_minutes);
            self.lock = Lock::default();
            (self.lock.on_start, self.lock.idle_minutes) = keep;
        }
        self
    }

    /// O que a página recebe ao abrir: tudo menos o bloqueio.
    pub fn for_page(&self) -> serde_json::Value {
        let mut value = serde_json::to_value(self).unwrap_or_default();
        if let Some(map) = value.as_object_mut() {
            map.remove("lock");
            map.insert("hasPassword".into(), self.lock.has_password().into());
        }
        value
    }

    /// Aplica o que veio da página, mantendo o que só o host controla.
    pub fn merge_from_page(&self, json: &str) -> Option<Self> {
        if json.len() > MAX_MESSAGE_LEN {
            return None;
        }
        #[derive(Deserialize)]
        struct Envelope {
            wl: String,
            data: Settings,
        }
        let envelope: Envelope = serde_json::from_str(json).ok()?;
        if envelope.wl != "settings" {
            return None;
        }
        let mut next = envelope.data.sanitized();
        next.zoom = self.zoom;
        next.lock = self.lock.clone();
        Some(next)
    }
}

/// Estado compartilhado entre a janela, o zoom e o canal com a página.
pub struct Store {
    path: Option<PathBuf>,
    current: Mutex<Settings>,
}

impl Store {
    pub fn load(path: Option<PathBuf>) -> Self {
        let current = path.as_deref().map(read_file).unwrap_or_default();
        Self {
            path,
            current: Mutex::new(current),
        }
    }

    pub fn get(&self) -> Settings {
        self.current.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Troca o estado e grava em disco se algo mudou.
    pub fn update(&self, change: impl FnOnce(&Settings) -> Option<Settings>) {
        let Ok(mut current) = self.current.lock() else {
            return;
        };
        let Some(next) = change(&current) else { return };
        if next == *current {
            return;
        }
        *current = next;
        if let Some(path) = &self.path {
            if let Err(error) = write_file(path, &*current) {
                eprintln!("falha ao salvar as preferências: {error}");
            }
        }
    }
}

fn read_file(path: &Path) -> Settings {
    let Ok(text) = fs::read_to_string(path) else {
        return Settings::default();
    };
    match serde_json::from_str::<Settings>(&text) {
        Ok(settings) => settings.sanitized(),
        Err(error) => {
            eprintln!("preferências corrompidas ({error}); usando o padrão");
            // Guarda o arquivo ruim para não perder o conteúdo de vez.
            let _ = fs::rename(path, path.with_extension("json.bad"));
            Settings::default()
        }
    }
}

/// Grava num arquivo temporário e troca de nome, para nunca deixar meio arquivo.
pub(crate) fn write_file<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, text)?;
    fs::rename(&temp, path)
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    #[test]
    fn valores_fora_do_limite_sao_corrigidos() {
        let mut s = Settings {
            zoom: 40.0,
            ..Default::default()
        };
        s.blur.intensity = 200;
        s.theme.colors.insert("accent".into(), "#AABBCC".into());
        s.theme.colors.insert("text".into(), "red".into());
        s.theme
            .colors
            .insert("desconhecida".into(), "#000000".into());
        s.theme.colors.insert("appBg".into(), "#12345".into());
        let s = s.sanitized();
        assert_eq!(s.zoom, ZOOM_MAX);
        assert_eq!(s.blur.intensity, BLUR_MAX);
        assert_eq!(s.theme.colors.len(), 1);
        assert_eq!(s.theme.colors["accent"], "#aabbcc");
        assert_eq!(
            Settings {
                zoom: f64::NAN,
                ..Default::default()
            }
            .sanitized()
            .zoom,
            1.0
        );
    }

    #[test]
    fn a_pagina_nao_altera_o_zoom() {
        let host = Settings {
            zoom: 1.25,
            ..Default::default()
        };
        let msg = r##"{"wl":"settings","data":{"zoom":3,"sidebarWidth":50,
            "blur":{"names":true,"photos":true,"intensity":1},
            "theme":{"enabled":true,"colors":{"accent":"#ff0000","x":"#000000"}}}}"##;
        let next = host.merge_from_page(msg).expect("mensagem válida");
        assert_eq!(next.zoom, 1.25);
        assert_eq!(next.sidebar_width, SIDEBAR_MIN);
        assert!(next.blur.names && next.blur.photos && !next.blur.messages);
        assert_eq!(next.blur.intensity, BLUR_MIN);
        assert_eq!(next.theme.colors.len(), 1);
    }

    #[test]
    fn a_pagina_nao_ve_nem_altera_o_bloqueio() {
        let mut host = Settings::default();
        host.lock = Lock {
            hash: "a".repeat(64),
            salt: "b".repeat(32),
            iterations: 10,
            on_start: true,
            idle_minutes: 5,
        };
        let host = host.sanitized();
        assert!(host.lock.has_password());
        let page = host.for_page();
        assert!(page.get("lock").is_none());
        assert_eq!(page["hasPassword"], true);

        let msg = r#"{"wl":"settings","data":{"lock":{"hash":"","salt":"","onStart":false},"sound":{"muteMessages":true}}}"#;
        let next = host.merge_from_page(msg).unwrap();
        assert_eq!(next.lock, host.lock);
        assert!(next.sound.mute_messages && !next.sound.mute_ringtone);
    }

    #[test]
    fn hash_invalido_remove_a_senha_mas_mantem_opcoes() {
        let mut s = Settings::default();
        s.lock = Lock {
            hash: "xyz".into(),
            salt: "b".repeat(32),
            iterations: 10,
            on_start: true,
            idle_minutes: 999,
        };
        let s = s.sanitized();
        assert!(!s.lock.has_password());
        assert!(s.lock.on_start);
        assert_eq!(s.lock.idle_minutes, IDLE_MAX_MINUTES);
    }

    #[test]
    fn mensagens_invalidas_sao_ignoradas() {
        let host = Settings::default();
        assert!(host.merge_from_page("nada").is_none());
        assert!(host
            .merge_from_page(r#"{"wl":"outra","data":{}}"#)
            .is_none());
        assert!(host.merge_from_page(r#"{"data":{}}"#).is_none());
        let huge = format!(
            r#"{{"wl":"settings","data":{{"x":"{}"}}}}"#,
            "a".repeat(MAX_MESSAGE_LEN)
        );
        assert!(host.merge_from_page(&huge).is_none());
    }

    #[test]
    fn grava_e_le_de_volta() {
        let dir = std::env::temp_dir().join(format!("wl-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        let store = Store::load(Some(path.clone()));
        store.update(|s| {
            let mut n = s.clone();
            n.zoom = 1.5;
            n.blur.messages = true;
            Some(n)
        });
        let again = Store::load(Some(path.clone())).get();
        assert_eq!(again.zoom, 1.5);
        assert!(again.blur.messages);

        fs::write(&path, "{quebrado").unwrap();
        assert_eq!(Store::load(Some(path.clone())).get(), Settings::default());
        assert!(path.with_extension("json.bad").exists());
        let _ = fs::remove_dir_all(dir);
    }
}
