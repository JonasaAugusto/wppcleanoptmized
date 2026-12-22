//! Nome e caminho de um arquivo baixado. Lógica pura (sem Windows), testada
//! no Linux também.
//!
//! O nome sugerido vem da página (atributo `download`, cabeçalho do servidor),
//! então é tratado como dado não confiável: só o último componente fica, sem
//! caracteres que o Windows recusa, sem nome reservado de dispositivo e com
//! tamanho limitado. A pasta nunca vem da página.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::ask::{Button, FileInfo, Question, STYLE_PRIMARY};

/// Sem resposta até aqui, o download é cancelado (o deferral nunca fica
/// pendurado).
pub const QUESTION_TTL_MS: u64 = 10 * 60 * 1000;

/// Comprimento máximo do caminho final (MAX_PATH é 260, com o terminador).
pub const MAX_PATH_LEN: usize = 259;
/// Nome usado quando não sobra nada do sugerido.
pub const FALLBACK_NAME: &str = "arquivo";
const MAX_NAME_LEN: usize = 180;

/// Tipos que o app abre com o programa padrão ("Abrir" no pop-up, no aviso
/// de concluído e lembrado): fotos, vídeo, áudio, PDF, texto e Office sem
/// macro. É uma lista branca: qualquer outro tipo (executável, script,
/// imagem de disco, atalho, Office com macro, HTML...) só pode ser salvo e
/// mostrado na pasta, porque abrir pode executar código ou contornar as
/// proteções do Windows.
const OPENABLE: &[&str] = &[
    // Fotos
    "jpg", "jpeg", "png", "gif", "webp", "bmp", "heic", "heif", "avif", "tif", "tiff",
    // Vídeo
    "mp4", "m4v", "mov", "avi", "mkv", "webm", "3gp", "wmv", "mpg", "mpeg", // Áudio
    "mp3", "m4a", "aac", "ogg", "oga", "opus", "wav", "flac", "wma", "amr",
    // Documentos
    "pdf", "txt", "csv", "docx", "xlsx", "pptx", "odt", "ods", "odp",
];

/// Tipos que executam código, instalam algo ou montam conteúdo ao abrir: o
/// pop-up avisa antes de salvar. (Abrir já não existe para nada fora de
/// `OPENABLE`; esta lista só decide o aviso.)
const DANGEROUS: &[&str] = &[
    "exe",
    "bat",
    "cmd",
    "com",
    "ps1",
    "psm1",
    "msi",
    "msp",
    "js",
    "jse",
    "vbs",
    "vbe",
    "wsf",
    "wsh",
    "scr",
    "pif",
    "lnk",
    "hta",
    "reg",
    "cpl",
    "jar",
    "inf",
    "scf",
    "url",
    "appx",
    "msix",
    "appinstaller",
    "chm",
    "msc",
    "iso",
    "img",
    "vhd",
    "vhdx",
    "rdp",
    "xll",
    "application",
    "appref-ms",
    "settingcontent-ms",
    "search-ms",
    "library-ms",
    "diagcab",
    "msu",
    "mst",
    "wsc",
    "sct",
    "ps1xml",
    "psd1",
    "py",
    "pyw",
    "vb",
    "ws",
    "gadget",
    "xbap",
    "docm",
    "xlsm",
    "pptm",
    "dotm",
    "xlam",
];

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", "COM¹", "COM²",
    "COM³", "LPT¹", "LPT²", "LPT³", "CONIN$", "CONOUT$",
];

/// Caracteres invisíveis que mudam a direção do texto: "fatura\u{202E}fdp.exe"
/// apareceria como "faturaexe.pdf" no pop-up e no Explorador.
fn is_bidi_format(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Último componente de um caminho escrito com `\` ou `/`.
pub fn last_component(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Nome seguro para gravar no Windows a partir do sugerido.
pub fn sanitize_file_name(raw: &str) -> String {
    let base = last_component(raw);
    let mut name: String = base
        .chars()
        .filter(|c| {
            !c.is_control()
                && !is_bidi_format(*c)
                && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        .collect();
    // O Windows apaga ponto e espaço no fim; no começo, espaço confunde.
    let trimmed = name.trim_end_matches(['.', ' ']).trim_start_matches(' ');
    name = trimmed.to_string();
    if name.chars().all(|c| c == '.') {
        name = FALLBACK_NAME.to_string();
    }
    // "CON", "con.txt" e "nul .tar.gz" abrem o dispositivo, não um arquivo.
    let device = name.split('.').next().unwrap_or("").trim_end_matches(' ');
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(device)) {
        name = format!("_{name}");
    }
    truncate_name(&name, MAX_NAME_LEN).unwrap_or_else(|| FALLBACK_NAME.to_string())
}

/// (nome sem extensão, extensão sem o ponto). ".bashrc" não tem extensão.
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => (&name[..i], &name[i + 1..]),
        _ => (name, ""),
    }
}

/// Extensão em minúsculas, sem o ponto.
pub fn extension(name: &str) -> String {
    split_ext(name).1.to_ascii_lowercase()
}

/// Abrir esse tipo executa código ou instala algo (o pop-up avisa).
pub fn is_dangerous(name: &str) -> bool {
    let ext = extension(name);
    DANGEROUS.contains(&ext.as_str())
}

/// O app pode abrir esse tipo com o programa padrão (lista branca).
pub fn can_open(name: &str) -> bool {
    let ext = extension(name);
    OPENABLE.contains(&ext.as_str())
}

/// Corta o nome (em caracteres UTF-16) preservando a extensão.
fn truncate_name(name: &str, max: usize) -> Option<String> {
    let len = name.encode_utf16().count();
    if len <= max {
        return Some(name.to_string());
    }
    let (stem, ext) = split_ext(name);
    let ext_len = if ext.is_empty() {
        0
    } else {
        ext.encode_utf16().count() + 1
    };
    if ext_len + 1 > max {
        return None;
    }
    let mut kept = String::new();
    let mut used = 0;
    for c in stem.chars() {
        let w = c.len_utf16();
        if used + w + ext_len > max {
            break;
        }
        kept.push(c);
        used += w;
    }
    let kept = kept.trim_end_matches(['.', ' ']);
    if kept.is_empty() {
        return None;
    }
    Some(if ext.is_empty() {
        kept.to_string()
    } else {
        format!("{kept}.{ext}")
    })
}

/// Caminho livre na pasta: `nome.ext`, `nome (1).ext`, `nome (2).ext`...
/// Livre = não existe no disco e não está reservado por outro download em
/// andamento (dois downloads com o mesmo nome ao mesmo tempo). O caminho fica
/// abaixo de MAX_PATH, encurtando o nome se preciso.
pub fn unique_path(
    dir: &Path,
    name: &str,
    exists: impl Fn(&Path) -> bool,
    reserved: &HashSet<PathBuf>,
) -> PathBuf {
    let dir_len = dir.as_os_str().to_string_lossy().encode_utf16().count() + 1;
    let room = MAX_PATH_LEN.saturating_sub(dir_len).max(12);
    for n in 0u32..10_000 {
        let candidate = if n == 0 {
            name.to_string()
        } else {
            let (stem, ext) = split_ext(name);
            if ext.is_empty() {
                format!("{stem} ({n})")
            } else {
                format!("{stem} ({n}).{ext}")
            }
        };
        let candidate = truncate_name(&candidate, room).unwrap_or_else(|| format!("{n}"));
        let path = dir.join(&candidate);
        if !exists(&path) && !reserved.contains(&path) {
            return path;
        }
    }
    dir.join(format!("{FALLBACK_NAME}-{}", reserved.len()))
}

/// Tamanho para mostrar, no formato brasileiro: "850 KB", "2,4 MB".
pub fn size_label(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        return format!("{bytes} bytes");
    }
    let (value, unit) = if b < KB * KB {
        (b / KB, "KB")
    } else if b < KB * KB * KB {
        (b / (KB * KB), "MB")
    } else {
        (b / (KB * KB * KB), "GB")
    };
    let text = if value >= 100.0 || unit == "KB" {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    };
    format!("{} {unit}", text.replace('.', ","))
}

/// Filtros da caixa "Salvar como": o tipo do arquivo e "Todos os arquivos".
pub fn filters_for(name: &str) -> Vec<(String, String)> {
    let ext = extension(name);
    let mut out = Vec::new();
    if !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        out.push((
            format!("Arquivo {} (*.{ext})", ext.to_ascii_uppercase()),
            format!("*.{ext}"),
        ));
    }
    out.push(("Todos os arquivos (*.*)".into(), "*.*".into()));
    out
}

/// Nome da pasta para mostrar ("Downloads", "Trabalho"); `C:\` vira "C:".
pub fn folder_name(path: &str) -> String {
    let trimmed = path.trim_end_matches(['\\', '/']);
    let last = last_component(trimmed);
    if last.is_empty() {
        trimmed.to_string()
    } else {
        last.to_string()
    }
}

/// Caminho para a página: a pasta do usuário do Windows vira "…", para o
/// nome de usuário não chegar ao script do WhatsApp.
pub fn abbreviate(path: &str, home: &str) -> String {
    let home = home.trim_end_matches(['\\', '/']);
    if !home.is_empty() && path.len() > home.len() {
        let (head, tail) = path.split_at(home.len());
        if head.eq_ignore_ascii_case(home) && tail.starts_with(['\\', '/']) {
            return format!("…{tail}");
        }
    }
    path.to_string()
}

/// Caminho absoluto do Windows (`C:\...` ou `\\servidor\...`), sem nada que
/// o torne ambíguo. A pasta padrão só é aceita assim.
pub fn is_absolute_windows(path: &str) -> bool {
    if path.is_empty() || path.len() > 1024 || path.chars().any(|c| c.is_control()) {
        return false;
    }
    let b = path.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\';
    let unc = path.starts_with("\\\\") && path.len() > 2 && !path.starts_with("\\\\?\\");
    (drive || unc) && !path.contains(['<', '>', '"', '|', '?', '*']) && !path[2..].contains(':')
}

/// Pop-up de um download: "Salvar em <pasta>" (primário, Enter), "Salvar
/// como…" e "Abrir" (só para os tipos de `OPENABLE`). Esc cancela. "Não
/// perguntar de novo" só lembra as duas formas de salvar: "Abrir" vale só
/// desta vez (o pop-up está ao alcance dos scripts da página, então nada que
/// abre arquivo fica automático).
pub fn question(name: &str, size: Option<u64>, folder: &str, missing: bool) -> Question {
    let dangerous = is_dangerous(name);
    let mut buttons = vec![
        Button::new("save", format!("Salvar em {folder}"), STYLE_PRIMARY)
            .hint("Direto na pasta, sem abrir o Explorador")
            .rememberable(),
        Button::new("saveAs", "Salvar como…", "")
            .hint("Escolha a pasta e o nome")
            .rememberable(),
    ];
    if can_open(name) {
        buttons.push(
            Button::new("open", "Abrir", "")
                .hint(format!("Só desta vez: salva em {folder} e abre")),
        );
    }
    let mut text = Vec::new();
    if missing {
        text.push(format!(
            "A pasta escolhida nas Configurações não existe mais. Por enquanto, os arquivos vão para {folder}."
        ));
    }
    if dangerous {
        text.push(
            "Este tipo de arquivo pode instalar programas ou mudar o computador. \
             Só abra se confiar em quem enviou."
                .to_string(),
        );
    }
    Question {
        kind: "download",
        title: "Onde salvar o arquivo?".into(),
        text: text.join("\n\n"),
        buttons,
        safe: "cancel".into(),
        focus: "save".into(),
        check: Some("Não perguntar de novo".into()),
        file: Some(FileInfo {
            name: name.to_string(),
            size: size.map(size_label).unwrap_or_default(),
        }),
        ttl_ms: Some(QUESTION_TTL_MS),
        hidden_ttl_ms: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nome_perde_caminho_e_caracteres_invalidos() {
        assert_eq!(sanitize_file_name("..\\..\\Windows\\evil.txt"), "evil.txt");
        assert_eq!(sanitize_file_name("a/b/c.pdf"), "c.pdf");
        assert_eq!(sanitize_file_name("re: <foto>?*.jpg"), "re foto.jpg");
        assert_eq!(sanitize_file_name("nota\u{0}\u{7}.txt"), "nota.txt");
        assert_eq!(
            sanitize_file_name("relatório final.pdf. . "),
            "relatório final.pdf"
        );
        assert_eq!(sanitize_file_name(""), FALLBACK_NAME);
        assert_eq!(sanitize_file_name("..."), FALLBACK_NAME);
        assert_eq!(sanitize_file_name("C:\\"), FALLBACK_NAME);
    }

    #[test]
    fn nomes_reservados_do_windows_ganham_prefixo() {
        assert_eq!(sanitize_file_name("CON"), "_CON");
        assert_eq!(sanitize_file_name("con.txt"), "_con.txt");
        assert_eq!(sanitize_file_name("Lpt9.tar.gz"), "_Lpt9.tar.gz");
        assert_eq!(sanitize_file_name("nul .txt"), "_nul .txt");
        assert_eq!(sanitize_file_name("CONSOLE.txt"), "CONSOLE.txt");
        assert_eq!(sanitize_file_name("com10.txt"), "com10.txt");
        // Dígitos sobrescritos e os consoles também abrem dispositivos.
        assert_eq!(sanitize_file_name("COM¹.txt"), "_COM¹.txt");
        assert_eq!(sanitize_file_name("lpt³"), "_lpt³");
        assert_eq!(sanitize_file_name("CONIN$"), "_CONIN$");
        assert_eq!(sanitize_file_name("conout$.log"), "_conout$.log");
    }

    #[test]
    fn controles_de_direcao_do_texto_saem_do_nome() {
        // "fatura<RLO>fdp.exe" aparece como "faturaexe.pdf".
        assert_eq!(sanitize_file_name("fatura\u{202E}fdp.exe"), "faturafdp.exe");
        assert_eq!(
            sanitize_file_name("\u{2066}a\u{2069}\u{200E}\u{200F}\u{061C}b.pdf"),
            "ab.pdf"
        );
        assert!(!can_open(&sanitize_file_name("fatura\u{202E}fdp.exe")));
    }

    #[test]
    fn nome_longo_e_cortado_sem_perder_a_extensao() {
        let long = format!("{}.pdf", "a".repeat(400));
        let out = sanitize_file_name(&long);
        assert!(out.ends_with(".pdf"));
        assert_eq!(out.encode_utf16().count(), MAX_NAME_LEN);
    }

    #[test]
    fn colisao_vira_numero_entre_parenteses() {
        let dir = Path::new("C:\\Users\\x\\Downloads");
        let on_disk: HashSet<PathBuf> = [dir.join("foto.jpg"), dir.join("foto (1).jpg")].into();
        let none = HashSet::new();
        let got = unique_path(dir, "foto.jpg", |p| on_disk.contains(p), &none);
        assert_eq!(got, dir.join("foto (2).jpg"));
        assert_eq!(
            unique_path(dir, "nova.jpg", |p| on_disk.contains(p), &none),
            dir.join("nova.jpg")
        );
        // Sem extensão.
        let disk2: HashSet<PathBuf> = [dir.join("LEIAME")].into();
        assert_eq!(
            unique_path(dir, "LEIAME", |p| disk2.contains(p), &none),
            dir.join("LEIAME (1)")
        );
    }

    #[test]
    fn dois_downloads_simultaneos_com_o_mesmo_nome_nao_colidem() {
        let dir = Path::new("D:\\Baixados");
        let mut reserved = HashSet::new();
        let first = unique_path(dir, "doc.pdf", |_| false, &reserved);
        reserved.insert(first.clone());
        let second = unique_path(dir, "doc.pdf", |_| false, &reserved);
        assert_eq!(first, dir.join("doc.pdf"));
        assert_eq!(second, dir.join("doc (1).pdf"));
    }

    #[test]
    fn caminho_fica_abaixo_de_max_path() {
        let dir = PathBuf::from(format!("C:\\{}", "p".repeat(200)));
        let name = format!("{}.docx", "n".repeat(170));
        let got = unique_path(&dir, &name, |_| false, &HashSet::new());
        assert!(got.to_string_lossy().encode_utf16().count() <= MAX_PATH_LEN);
        assert!(got.to_string_lossy().ends_with(".docx"));
    }

    #[test]
    fn tipos_perigosos() {
        for n in [
            "setup.exe",
            "x.BAT",
            "a.cmd",
            "s.ps1",
            "i.msi",
            "v.js",
            "v.vbs",
            "t.scr",
            "l.lnk",
            "h.hta",
            "r.reg",
        ] {
            assert!(is_dangerous(n), "{n}");
        }
        for n in [
            "foto.jpg",
            "doc.pdf",
            "planilha.xlsx",
            "exe",
            "arquivo",
            "json.json",
            "a.exe.txt",
        ] {
            assert!(!is_dangerous(n), "{n}");
        }
        // Tipos que a revisão achou fora da lista antiga.
        for n in [
            "a.chm",
            "a.msc",
            "a.iso",
            "a.img",
            "a.vhd",
            "a.vhdx",
            "a.rdp",
            "a.xll",
            "a.application",
            "a.appref-ms",
            "a.settingcontent-ms",
            "a.search-ms",
            "a.library-ms",
            "a.diagcab",
            "a.msu",
            "a.mst",
            "a.wsc",
            "a.sct",
            "a.ps1xml",
            "a.psd1",
            "a.py",
            "a.pyw",
            "a.vb",
            "a.ws",
            "a.gadget",
            "a.xbap",
            "a.docm",
            "a.xlsm",
        ] {
            assert!(is_dangerous(n), "{n}");
        }
    }

    #[test]
    fn abrir_so_para_a_lista_branca() {
        for n in [
            "foto.JPG",
            "foto.jpeg",
            "a.png",
            "a.webp",
            "a.heic",
            "v.mp4",
            "v.mov",
            "audio.ogg",
            "audio.opus",
            "a.mp3",
            "doc.pdf",
            "nota.txt",
            "p.xlsx",
            "d.docx",
            "s.pptx",
            "a.odt",
            "dados.csv",
        ] {
            assert!(can_open(n), "{n}");
        }
        for n in [
            "setup.exe",
            "a.msi",
            "a.js",
            "a.chm",
            "a.iso",
            "a.vhdx",
            "a.lnk",
            "a.url",
            "a.html",
            "a.htm",
            "a.mht",
            "a.svg",
            "a.docm",
            "a.xlsm",
            "a.cer",
            "a.zip",
            "a.json",
            "a.library-ms",
            "arquivo",
            "exe",
            "a.pdf.exe",
            "a.jpg.scr",
        ] {
            assert!(!can_open(n), "{n}");
        }
    }

    #[test]
    fn tamanho_no_formato_brasileiro() {
        assert_eq!(size_label(512), "512 bytes");
        assert_eq!(size_label(850 * 1024), "850 KB");
        assert_eq!(size_label(2_516_582), "2,4 MB");
        assert_eq!(size_label(150 * 1024 * 1024), "150 MB");
        assert_eq!(size_label(3 * 1024 * 1024 * 1024), "3,0 GB");
    }

    #[test]
    fn filtros_da_caixa_salvar_como() {
        let f = filters_for("contrato.pdf");
        assert_eq!(f[0], ("Arquivo PDF (*.pdf)".into(), "*.pdf".into()));
        assert_eq!(f.last().unwrap().1, "*.*");
        assert_eq!(filters_for("sem_extensao").len(), 1);
        assert_eq!(filters_for("x.p;df").len(), 1);
    }

    #[test]
    fn pasta_para_a_pagina_sem_o_nome_do_usuario() {
        assert_eq!(folder_name("C:\\Users\\ana\\Downloads"), "Downloads");
        assert_eq!(folder_name("D:\\Trabalho\\"), "Trabalho");
        assert_eq!(folder_name("E:\\"), "E:");
        assert_eq!(
            abbreviate("C:\\Users\\Ana\\Documentos\\Notas", "C:\\Users\\ana"),
            "…\\Documentos\\Notas"
        );
        assert_eq!(
            abbreviate("C:\\Users\\Anabela\\x", "C:\\Users\\Ana"),
            "C:\\Users\\Anabela\\x"
        );
        assert_eq!(abbreviate("D:\\Arquivos", "C:\\Users\\ana"), "D:\\Arquivos");
    }

    #[test]
    fn popup_de_download_tem_tres_saidas_e_esc_cancela() {
        let q = question("foto.jpg", Some(2_516_582), "Downloads", false);
        let ids: Vec<&str> = q.buttons.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(ids, ["save", "saveAs", "open"]);
        assert_eq!(q.buttons[0].label, "Salvar em Downloads");
        assert_eq!(q.buttons[0].style, STYLE_PRIMARY);
        assert_eq!(q.buttons[1].label, "Salvar como…");
        assert_eq!(q.buttons[2].label, "Abrir");
        // "Não perguntar de novo" lembra só as formas de salvar.
        assert!(q.can_remember("save") && q.can_remember("saveAs"));
        assert!(!q.can_remember("open") && !q.can_remember("cancel"));
        assert_eq!(q.buttons[2].hint, "Só desta vez: salva em Downloads e abre");
        assert_eq!((q.focus.as_str(), q.safe.as_str()), ("save", "cancel"));
        assert!(!q.allows("apagar") && q.allows("cancel"));
        assert_eq!(q.check.as_deref(), Some("Não perguntar de novo"));
        let file = q.file.as_ref().unwrap();
        assert_eq!(
            (file.name.as_str(), file.size.as_str()),
            ("foto.jpg", "2,4 MB")
        );
        assert_eq!(q.ttl_ms, Some(QUESTION_TTL_MS));
        assert!(q.text.is_empty());
        // Pasta trocada: o rótulo diz qual é.
        let q = question("a.pdf", None, "Documentos", false);
        assert_eq!(q.buttons[0].label, "Salvar em Documentos");
        assert!(q.file.as_ref().unwrap().size.is_empty());
        // Nada de "assinatura".
        assert!(!format!("{q:?}").to_lowercase().contains("assin"));
    }

    #[test]
    fn executavel_nao_tem_abrir_e_avisa() {
        let q = question("setup.exe", Some(10), "Downloads", false);
        assert!(q.buttons.iter().all(|b| b.id != "open"));
        assert!(!q.allows("open"));
        assert!(q.text.contains("instalar programas"));
        // Fora da lista branca sem ser executável: sem "Abrir", sem susto.
        let q = question("fotos.zip", Some(10), "Downloads", false);
        assert!(!q.allows("open") && q.text.is_empty());
        let q = question("pagina.html", None, "Downloads", false);
        assert!(!q.allows("open"));
    }

    #[test]
    fn pasta_que_sumiu_e_avisada() {
        let q = question("a.pdf", None, "Downloads", true);
        assert!(q.text.contains("não existe mais"));
    }

    #[test]
    fn so_caminho_absoluto_do_windows_vale_como_pasta() {
        assert!(is_absolute_windows("C:\\Users\\ana\\Downloads"));
        assert!(is_absolute_windows("\\\\nas\\fotos"));
        assert!(!is_absolute_windows("Downloads"));
        assert!(!is_absolute_windows("..\\x"));
        assert!(!is_absolute_windows("C:relativo"));
        assert!(!is_absolute_windows("/home/x"));
        assert!(!is_absolute_windows("\\\\?\\C:\\x"));
        assert!(!is_absolute_windows("C:\\a\\b:c"));
        assert!(!is_absolute_windows("C:\\a\u{0}b"));
        assert!(!is_absolute_windows(""));
    }
}
