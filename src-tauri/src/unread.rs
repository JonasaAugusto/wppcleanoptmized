//! Leitura do contador de não lidas a partir do título do documento.

/// Extrai o contador de um título como `"(3) WhatsApp"`.
///
/// Só aceita o contador no início do título, no formato `(N)` ou `(N+)`, seguido
/// de espaço ou do fim da string. Qualquer outra coisa vale zero.
pub fn parse_unread(title: &str) -> u32 {
    // O WhatsApp pode prefixar marcas invisíveis de direção de texto.
    let title = title.trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{feff}')
    });

    let Some((inside, after)) = title.strip_prefix('(').and_then(|t| t.split_once(')')) else {
        return 0;
    };
    if !after.is_empty() && !after.starts_with(char::is_whitespace) {
        return 0;
    }

    let digits = inside.strip_suffix('+').unwrap_or(inside);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return 0;
    }
    // Só há dígitos aqui, então a única falha possível é estouro.
    digits.parse().unwrap_or(u32::MAX)
}

/// Texto do tooltip do ícone da bandeja.
pub fn tooltip(app_name: &str, count: u32) -> String {
    match count {
        0 => app_name.to_string(),
        1 => format!("{app_name} - 1 não lida"),
        n => format!("{app_name} - {n} não lidas"),
    }
}

/// Título da janela (e da barra de tarefas).
pub fn window_title(app_name: &str, count: u32) -> String {
    match count {
        0 => app_name.to_string(),
        n => format!("({n}) {app_name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_contador_no_inicio() {
        assert_eq!(parse_unread("(3) WhatsApp"), 3);
        assert_eq!(parse_unread("(1) WhatsApp"), 1);
        assert_eq!(parse_unread("(128) WhatsApp"), 128);
        assert_eq!(parse_unread("(7)"), 7);
    }

    #[test]
    fn aceita_sufixo_mais_e_marcas_invisiveis() {
        assert_eq!(parse_unread("(99+) WhatsApp"), 99);
        assert_eq!(parse_unread("\u{200e}(2) WhatsApp"), 2);
        assert_eq!(parse_unread("  (4) WhatsApp"), 4);
    }

    #[test]
    fn sem_contador_vale_zero() {
        assert_eq!(parse_unread(""), 0);
        assert_eq!(parse_unread("WhatsApp"), 0);
        assert_eq!(parse_unread("WhatsApp (3)"), 0);
        assert_eq!(parse_unread("(0) WhatsApp"), 0);
    }

    #[test]
    fn formatos_invalidos_valem_zero() {
        for title in [
            "()",
            "(+) WhatsApp",
            "(abc) WhatsApp",
            "(-1) WhatsApp",
            "(+3) WhatsApp",
            "( 3) WhatsApp",
            "(3 WhatsApp",
            "3) WhatsApp",
            "(3)WhatsApp",
        ] {
            assert_eq!(parse_unread(title), 0, "título: {title:?}");
        }
    }

    #[test]
    fn estouro_satura() {
        assert_eq!(parse_unread("(99999999999999999999) WhatsApp"), u32::MAX);
    }

    #[test]
    fn textos_derivados() {
        assert_eq!(tooltip("App", 0), "App");
        assert_eq!(tooltip("App", 1), "App - 1 não lida");
        assert_eq!(tooltip("App", 5), "App - 5 não lidas");
        assert_eq!(window_title("App", 0), "App");
        assert_eq!(window_title("App", 5), "(5) App");
    }
}
