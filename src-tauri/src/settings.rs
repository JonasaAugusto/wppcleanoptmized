//! Preferências do app, gravadas em `settings.json` na pasta de configuração.
//!
//! A página remota pode propor mudanças (tema, blur, barra lateral) pelo canal
//! `chrome.webview.postMessage`. Como qualquer script da página consegue usar o
//! mesmo canal, tudo o que chega é revalidado aqui: chaves fora da lista são
//! descartadas, cores só passam no formato `#rrggbb` e números são limitados.
//! O zoom e o bloqueio (senha) nunca vêm da página: só o host os altera, e o
//! bloqueio nem é enviado a ela. Dos downloads a página só liga e desliga o
//! "perguntar": a pasta padrão só muda pelo seletor de pasta do Windows (ou
//! volta à de fábrica em "Restaurar"), e a ação lembrada só por uma
//! resposta a um pop-up que o host abriu, com "Não perguntar de novo"
//! marcado. Só as duas formas de salvar podem ficar lembradas: "Abrir" é
//! sempre uma escolha de cada vez (um script da página consegue responder o
//! pop-up, então nada que abre arquivo fica automático). A página nem recebe
//! o caminho inteiro da pasta (o nome do usuário do Windows fica de fora).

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
    pub downloads: Downloads,
}

/// Ações de download que podem ser lembradas ("Não perguntar de novo").
/// "Abrir" nunca: abre só por escolha a cada vez.
pub const DOWNLOAD_ACTIONS: &[&str] = &["save", "saveAs"];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Downloads {
    /// Pergunta onde salvar cada arquivo (pop-up com três opções).
    pub ask: bool,
    /// Sem perguntar: "save" salva na pasta padrão, "saveAs" abre direto a
    /// caixa "Salvar como" do Windows. Outro valor (inclusive "open") vira
    /// "save".
    pub action: String,
    /// Pasta padrão; vazio = Downloads do Windows (resolvida na hora, então
    /// acompanha se o Windows mudar a pasta de lugar).
    pub folder: String,
}

impl Default for Downloads {
    fn default() -> Self {
        Self {
            ask: true,
            action: "save".into(),
            folder: String::new(),
        }
    }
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
            downloads: Downloads::default(),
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
        if !DOWNLOAD_ACTIONS.contains(&self.downloads.action.as_str()) {
            self.downloads.action = "save".into();
        }
        if !crate::download_name::is_absolute_windows(&self.downloads.folder) {
            self.downloads.folder.clear();
        }
        self
    }

    /// O que a página recebe ao abrir: tudo menos o bloqueio, e da pasta de
    /// downloads só o nome e o caminho abreviado.
    pub fn for_page(&self) -> serde_json::Value {
        let home = std::env::var("USERPROFILE").unwrap_or_default();
        self.for_page_with_home(&home)
    }

    pub fn for_page_with_home(&self, home: &str) -> serde_json::Value {
        use crate::download_name::{abbreviate, folder_name};
        let mut value = serde_json::to_value(self).unwrap_or_default();
        if let Some(map) = value.as_object_mut() {
            map.remove("lock");
            map.insert("hasPassword".into(), self.lock.has_password().into());
            let d = &self.downloads;
            let custom = !d.folder.is_empty();
            map.insert(
                "downloads".into(),
                serde_json::json!({
                    "ask": d.ask,
                    "action": d.action,
                    "custom": custom,
                    "folderName": if custom { folder_name(&d.folder) } else { "Downloads".into() },
                    "folderPath": if custom { abbreviate(&d.folder, home) } else { String::new() },
                }),
            );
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
        let raw: serde_json::Value = serde_json::from_str(json).ok()?;
        let envelope: Envelope = serde_json::from_value(raw.clone()).ok()?;
        if envelope.wl != "settings" {
            return None;
        }
        let mut next = envelope.data.sanitized();
        next.zoom = self.zoom;
        next.lock = self.lock.clone();
        // Downloads: a página só muda o "perguntar". Sem o campo (script de
        // outra versão), nada muda. Desligar o "perguntar" pelas Configurações
        // salva direto na pasta padrão; abrir o Explorador sempre só fica
        // lembrado por uma resposta a um pop-up do host.
        let mut downloads = self.downloads.clone();
        if raw["data"]["downloads"]["ask"].is_boolean() {
            let ask = next.downloads.ask;
            if downloads.ask && !ask {
                downloads.action = "save".into();
            }
            downloads.ask = ask;
        }
        next.downloads = downloads;
        Some(next)
    }

    /// Resposta "Não perguntar de novo" a um pop-up de download do host.
    /// Só salvar (na pasta padrão ou pela caixa do Windows); "open" é recusado.
    pub fn remember_download(&self, action: &str) -> Option<Self> {
        if !DOWNLOAD_ACTIONS.contains(&action) {
            return None;
        }
        let mut next = self.clone();
        next.downloads.ask = false;
        next.downloads.action = action.into();
        Some(next)
    }

    /// Pasta escolhida no seletor do Windows; vazio volta para Downloads.
    pub fn with_download_folder(&self, folder: &str) -> Self {
        let mut next = self.clone();
        next.downloads.folder = folder.into();
        next.sanitized()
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
    fn downloads_padrao_de_fabrica_pergunta_e_usa_a_pasta_do_windows() {
        let d = Settings::default().downloads;
        assert!(d.ask);
        assert_eq!(d.action, "save");
        assert!(d.folder.is_empty());
        // settings.json de antes da 1.3.3, sem o campo.
        let old: Settings = serde_json::from_str(r#"{"zoom":1.1}"#).unwrap();
        assert_eq!(old.downloads, Downloads::default());
    }

    #[test]
    fn downloads_invalidos_sao_corrigidos() {
        let mut s = Settings::default();
        s.downloads = Downloads {
            ask: false,
            action: "rodar".into(),
            folder: "..\\relativo".into(),
        };
        let s = s.sanitized();
        assert_eq!(s.downloads.action, "save");
        assert!(s.downloads.folder.is_empty());
        assert!(!s.downloads.ask);
        let s = Settings::default().with_download_folder("D:\\Arquivos");
        assert_eq!(s.downloads.folder, "D:\\Arquivos");
        assert!(Settings::default()
            .with_download_folder("C:\\a\u{0}")
            .downloads
            .folder
            .is_empty());
    }

    #[test]
    fn a_pagina_nao_escolhe_pasta_nem_acao_de_download() {
        let host = Settings::default().with_download_folder("D:\\Arquivos");
        let msg = r#"{"wl":"settings","data":{"downloads":{"ask":true,"action":"open","folder":"C:\\Windows\\System32"}}}"#;
        let next = host.merge_from_page(msg).unwrap();
        assert_eq!(next.downloads.folder, "D:\\Arquivos");
        assert_eq!(next.downloads.action, "save");
        assert!(next.downloads.ask);

        // Ação lembrada pelo host fica; desligar o "perguntar" pela página
        // volta a salvar direto.
        let host = host.remember_download("saveAs").unwrap();
        assert!(!host.downloads.ask);
        let on = host
            .merge_from_page(r#"{"wl":"settings","data":{"downloads":{"ask":true}}}"#)
            .unwrap();
        assert!(on.downloads.ask);
        assert_eq!(on.downloads.action, "saveAs");
        let off = on
            .merge_from_page(
                r#"{"wl":"settings","data":{"downloads":{"ask":false,"action":"saveAs"}}}"#,
            )
            .unwrap();
        assert!(!off.downloads.ask);
        assert_eq!(off.downloads.action, "save");

        // Sem o campo, nada muda.
        let same = host
            .merge_from_page(r#"{"wl":"settings","data":{"sound":{"muteMessages":true}}}"#)
            .unwrap();
        assert_eq!(same.downloads, host.downloads);
        assert!(host.remember_download("executar").is_none());
    }

    #[test]
    fn abrir_nunca_fica_lembrado_nas_preferencias() {
        // Nem por resposta a um pop-up, nem por arquivo de preferências antigo
        // ou editado: "open" vira "save".
        assert!(Settings::default().remember_download("open").is_none());
        let mut s = Settings::default();
        s.downloads.ask = false;
        s.downloads.action = "open".into();
        let s = s.sanitized();
        assert_eq!(
            (s.downloads.ask, s.downloads.action.as_str()),
            (false, "save")
        );
        let page = Settings::default()
            .merge_from_page(
                r#"{"wl":"settings","data":{"downloads":{"ask":false,"action":"open"}}}"#,
            )
            .unwrap();
        assert_eq!(page.downloads.action, "save");
        assert!(!DOWNLOAD_ACTIONS.contains(&"open"));
    }

    #[test]
    fn a_pagina_recebe_so_o_nome_da_pasta_e_o_caminho_abreviado() {
        let s = Settings::default().with_download_folder("C:\\Users\\ana\\Documentos\\Notas");
        let page = s.for_page_with_home("C:\\Users\\ana");
        let d = &page["downloads"];
        assert_eq!(d["folderName"], "Notas");
        assert_eq!(d["folderPath"], "…\\Documentos\\Notas");
        assert_eq!(d["custom"], true);
        assert!(d.get("folder").is_none());
        assert!(!page.to_string().contains("ana"));
        let d = &Settings::default().for_page_with_home("C:\\Users\\ana")["downloads"];
        assert_eq!(d["folderName"], "Downloads");
        assert_eq!(d["custom"], false);
        assert_eq!(d["ask"], true);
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
