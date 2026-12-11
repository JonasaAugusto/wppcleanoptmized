//! Regras de origem: o que fica dentro do app e o que vai para o navegador.

use url::Url;

pub const WHATSAPP_URL: &str = "https://web.whatsapp.com";

/// Verdadeiro somente para a origem exata `https://web.whatsapp.com`
/// (esquema, host e porta).
pub fn is_whatsapp(uri: &str) -> bool {
    Url::parse(uri).is_ok_and(|url| url.origin().ascii_serialization() == WHATSAPP_URL)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Destination {
    /// Carrega na própria webview.
    Internal,
    /// Abre no programa padrão do Windows.
    External,
    /// Ignora. Conteúdo remoto não deve acionar protocolos arbitrários.
    Blocked,
}

pub fn destination(url: &Url) -> Destination {
    match url.scheme() {
        "https" | "blob" if is_whatsapp(url.as_str()) => Destination::Internal,
        "about" if url.as_str() == "about:blank" => Destination::Internal,
        "http" | "https" | "mailto" | "tel" => Destination::External,
        _ => Destination::Blocked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origem_exata() {
        assert!(is_whatsapp("https://web.whatsapp.com"));
        assert!(is_whatsapp("https://web.whatsapp.com/"));
        assert!(is_whatsapp("https://web.whatsapp.com:443/qualquer?x=1"));
    }

    #[test]
    fn origens_parecidas_sao_recusadas() {
        for uri in [
            "http://web.whatsapp.com/",
            "https://web.whatsapp.com:8443/",
            "https://whatsapp.com/",
            "https://www.whatsapp.com/",
            "https://web.whatsapp.com.evil.example/",
            "https://evil.web.whatsapp.com/",
            "https://web.whatsapp.com@evil.example/",
            "https://evil.example/?u=https://web.whatsapp.com",
            "about:blank",
            "data:text/html,oi",
            "",
            "nao e url",
        ] {
            assert!(!is_whatsapp(uri), "deveria recusar {uri:?}");
        }
    }

    #[test]
    fn destino_dos_links() {
        let to = |s: &str| destination(&Url::parse(s).unwrap());
        assert_eq!(to("https://web.whatsapp.com/"), Destination::Internal);
        assert_eq!(
            to("blob:https://web.whatsapp.com/abc"),
            Destination::Internal
        );
        assert_eq!(to("about:blank"), Destination::Internal);
        assert_eq!(to("https://example.com/"), Destination::External);
        assert_eq!(to("http://web.whatsapp.com/"), Destination::External);
        assert_eq!(to("https://faq.whatsapp.com/x"), Destination::External);
        assert_eq!(to("mailto:a@example.com"), Destination::External);
        assert_eq!(
            to("file:///C:/Windows/System32/calc.exe"),
            Destination::Blocked
        );
        assert_eq!(
            to("ms-windows-store://pdp/?productid=x"),
            Destination::Blocked
        );
        assert_eq!(to("javascript:alert(1)"), Destination::Blocked);
        assert_eq!(to("blob:https://evil.example/abc"), Destination::Blocked);
    }
}
