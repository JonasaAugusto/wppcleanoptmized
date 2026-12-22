//! Várias contas do WhatsApp no mesmo app, sem limite.
//!
//! Cada conta tem a sua janela e o seu perfil do WebView2. A conta principal
//! usa o perfil padrão, então quem já usava o app continua logado. Cada conta
//! extra recebe um identificador aleatório de 16 bytes, que o Tauri usa como
//! perfil nomeado do WebView2 (`EBWebView/WV2Profile_<hex>`): cookies,
//! IndexedDB, localStorage, cache e service worker ficam separados, e uma conta
//! não enxerga a sessão da outra. Perfis da mesma pasta de dados dividem o
//! processo do navegador, o da GPU e o de rede, então uma conta extra custa
//! basicamente o processo da página dela (e o do service worker), não um
//! navegador inteiro, como custaria uma pasta de dados própria para cada uma.
//!
//! Só a conta em foco fica visível. As outras ficam escondidas e com o alvo de
//! memória baixo (o mesmo modo da bandeja), mas rodando: mensagens,
//! notificações e chamadas continuam chegando em todas. Suspender as outras
//! (TrySuspend) pararia os timers da página e as notificações.
//!
//! A página só pede (adicionar, trocar, remover, voltar); quem decide é o
//! host. Remover uma conta pede confirmação num pop-up do app dentro da
//! página (com o tema escolhido; veja `prompt`). Esse pop-up está ao alcance
//! dos scripts do WhatsApp Web, então a remoção é reversível: a conta sai da
//! lista e a janela fecha, mas o perfil (a sessão) fica onde está, numa
//! lixeira do app (`trash` no arquivo das contas) por `TRASH_DAYS` dias. O
//! aviso final traz "Desfazer", e as Configurações listam as removidas com
//! "Restaurar". Só o prazo (conferido a cada hora e ao abrir o app) tira uma
//! conta da lixeira e apaga o perfil: a lixeira não tem teto por quantidade,
//! então encher a lixeira (por exemplo, com contas novas criadas e removidas
//! por um script) não empurra para fora uma conta removida antes. A exceção
//! é a conta adicionada que nunca foi vinculada (o QR code nunca foi lido):
//! ela não tem sessão a perder, então não entra na lixeira e o perfil é
//! apagado na hora, tanto pelo "Remover" quanto pelo "Voltar" da tela do QR
//! code (este sem perguntar; veja `go_back`). "Nunca vinculada" é o que a
//! página informou, como no "Voltar": um script que escondesse a vinculação
//! desde a leitura do QR code já apagaria essa conta pelo "Voltar".
//!
//! O mesmo número pode acabar vinculado em duas contas (o QR code da conta
//! nova lido com o celular da conta que já estava aberta). As duas janelas
//! mostram então a mesma foto e as mesmas não lidas. A foto de perfil
//! informada nesta execução identifica isso (`Session`): a cópia some da
//! barra, não conta duas vezes nas não lidas e o host oferece removê-la.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Manager, Runtime, WebviewWindow};
use webview2_com::{take_pwstr, Microsoft::Web::WebView2::Win32::*};
use windows_core::{Interface, PCWSTR, PWSTR};

use crate::ask::{Button, Question, STYLE_DANGER, STYLE_PRIMARY};
use crate::{bridge, lock, memory, origin, prompt, settings};

/// Conta principal: perfil padrão do WebView2 e janela `main`.
pub const MAIN_ID: &str = "main";
const LABEL_PREFIX: &str = "conta-";
/// Ao abrir o app, as contas extras sobem uma de cada vez, sem pico de CPU.
const STAGGER: Duration = Duration::from_secs(3);
const MAX_PHOTO_LEN: usize = 2048;
/// Tentativas de apagar o perfil de uma conta removida. O WebView2 solta os
/// arquivos pouco depois de a janela fechar; o que sobrar fica para a próxima
/// vez que o app abrir.
const REMOVE_TRIES: u32 = 5;
const REMOVE_WAIT: Duration = Duration::from_secs(3);
/// Dias que uma conta removida fica na lixeira, restaurável, antes de o
/// perfil ser apagado.
pub const TRASH_DAYS: u64 = 7;
pub const TRASH_SECS: u64 = TRASH_DAYS * 24 * 60 * 60;
/// De quanto em quanto tempo a lixeira é conferida com o app aberto.
const TRASH_CHECK: Duration = Duration::from_secs(60 * 60);
/// Pergunta de conta numa janela escondida pela troca de conta vale
/// "Manter" depois disto (o pedido pode ser refeito na janela nova).
pub const ACCOUNT_QUESTION_HIDDEN_MS: u64 = 20_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Account {
    /// `main` ou 32 dígitos hexadecimais (o perfil do WebView2).
    pub id: String,
    /// Foto de perfil informada pela página da própria conta.
    pub photo: String,
    /// Adicionada pelo "+ WhatsApp" e ainda não vinculada (o QR code nunca foi
    /// lido). Só uma conta assim sai pelo "Voltar" sem confirmação. Contas
    /// gravadas antes da 1.3.1 não têm o campo e ficam `false`.
    pub fresh: bool,
    /// Já apareceu logada neste computador (lista de conversas ou foto de
    /// perfil). Fica gravado mesmo depois de a conta cair no QR code, quando a
    /// foto é apagada. Contas gravadas antes da 1.3.2 não têm o campo: sem
    /// foto e sem esta marca não há como saber se foram vinculadas, então
    /// também não são apagadas sem confirmação (só `fresh` é).
    pub linked: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Accounts {
    /// Sempre começa pela principal; as extras vêm na ordem em que entraram.
    pub list: Vec<Account>,
    /// Conta em foco, que volta a ser a da frente quando o app abre.
    pub active: String,
    /// Perfis de contas removidas que ainda não puderam ser apagados.
    pub pending_removal: Vec<String>,
    /// Lixeira: contas removidas cujo perfil ainda existe e pode voltar.
    pub trash: Vec<Removed>,
}

/// Conta na lixeira: fora da lista e sem janela, com o perfil intacto.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Removed {
    pub account: Account,
    /// Quando saiu (segundos desde 1970).
    pub removed_at: u64,
    /// Posição na lista quando saiu (1 = logo depois da principal).
    pub position: usize,
    /// Era a conta da frente: ao restaurar, volta para a frente.
    pub active: bool,
}

impl Default for Accounts {
    fn default() -> Self {
        Self {
            list: vec![Account {
                id: MAIN_ID.into(),
                ..Account::default()
            }],
            active: MAIN_ID.into(),
            pending_removal: Vec::new(),
            trash: Vec::new(),
        }
    }
}

/// O que aconteceu com uma conta removida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    /// Na lixeira, com a sessão: "Desfazer" e "Restaurar" a devolvem.
    Trashed,
    /// Nunca vinculada: saiu de vez (não havia sessão a perder).
    Discarded,
}

/// Agora, em segundos desde 1970 (o relógio da lixeira).
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn is_extra_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn id_from_bytes(bytes: &[u8; 16]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Rótulo da janela de uma conta.
pub fn label_for(id: &str) -> String {
    if id == MAIN_ID {
        crate::MAIN_WINDOW.to_string()
    } else {
        format!("{LABEL_PREFIX}{id}")
    }
}

/// Conta dona de uma janela; `None` para janelas que não são de conta.
pub fn id_for_label(label: &str) -> Option<&str> {
    if label == crate::MAIN_WINDOW {
        return Some(MAIN_ID);
    }
    label
        .strip_prefix(LABEL_PREFIX)
        .filter(|id| is_extra_id(id))
}

/// Perfil do WebView2 da conta; a principal fica no perfil padrão.
pub fn profile_for(id: &str) -> Option<[u8; 16]> {
    if !is_extra_id(id) {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&id[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Só fotos servidas pelo próprio WhatsApp (`https://*.whatsapp.net`).
pub fn is_photo_url(value: &str) -> bool {
    value.len() <= MAX_PHOTO_LEN
        && url::Url::parse(value).is_ok_and(|url| {
            url.scheme() == "https"
                && url.username().is_empty()
                && url.password().is_none()
                && url.port().is_none()
                && url
                    .host_str()
                    .is_some_and(|host| host.ends_with(".whatsapp.net"))
        })
}

/// Identidade de uma foto de perfil: host e caminho, sem a query. A query
/// (`oh`, `oe`...) é a assinatura do CDN e muda de uma sessão para outra; o
/// caminho é o arquivo da foto. Duas contas logadas com a mesma chave são o
/// mesmo WhatsApp aberto duas vezes neste computador.
pub fn photo_key(value: &str) -> Option<String> {
    if !is_photo_url(value) {
        return None;
    }
    let url = url::Url::parse(value).ok()?;
    Some(format!("{}{}", url.host_str()?, url.path()))
}

/// O que as páginas informaram nesta execução (não é gravado): a foto de
/// perfil de quem está logado e quem está parado no QR code.
#[derive(Default, Debug, Clone)]
pub struct Session {
    /// Conta -> `photo_key` da foto que a página dela mostra agora.
    pub live: HashMap<String, String>,
    /// Contas cuja página está no QR code (sem login).
    pub offline: HashSet<String>,
    /// Cópias (mesmo WhatsApp de outra conta) cuja remoção já foi oferecida.
    pub offered: HashSet<String>,
}

impl Session {
    /// Foto da conta logada agora; conta no QR code não tem.
    fn key(&self, id: &str) -> Option<&String> {
        self.live.get(id).filter(|_| !self.offline.contains(id))
    }
}

impl Accounts {
    /// Principal primeiro e uma vez só, extras válidas e sem repetição.
    pub fn sanitized(mut self) -> Self {
        let mut list = Self::default().list;
        let mut main_seen = false;
        for mut account in std::mem::take(&mut self.list) {
            if !is_photo_url(&account.photo) {
                account.photo.clear();
            }
            // Conta que já mostrou a foto de perfil foi vinculada.
            if !account.photo.is_empty() {
                account.linked = true;
            }
            if account.linked {
                account.fresh = false;
            }
            if account.id == MAIN_ID {
                if !main_seen {
                    main_seen = true;
                    list[0].photo = account.photo;
                    list[0].linked = account.linked;
                }
            } else if is_extra_id(&account.id) && !list.iter().any(|a| a.id == account.id) {
                list.push(account);
            }
        }
        self.list = list;
        if !self.contains(&self.active) {
            self.active = MAIN_ID.into();
        }
        let mut pending: Vec<String> = Vec::new();
        for id in std::mem::take(&mut self.pending_removal) {
            if is_extra_id(&id) && !self.contains(&id) && !pending.contains(&id) {
                pending.push(id);
            }
        }
        self.pending_removal = pending;
        let mut trash: Vec<Removed> = Vec::new();
        for mut removed in std::mem::take(&mut self.trash) {
            let id = removed.account.id.clone();
            if !is_extra_id(&id)
                || self.contains(&id)
                || self.pending_removal.contains(&id)
                || trash.iter().any(|r| r.account.id == id)
            {
                continue;
            }
            if !is_photo_url(&removed.account.photo) {
                removed.account.photo.clear();
            }
            removed.position = removed.position.max(1);
            trash.push(removed);
        }
        self.trash = trash;
        self
    }

    /// Tira da lista a conta extra cuja remoção foi confirmada, numa única
    /// alteração. Conta nunca vinculada (`fresh`) não tem sessão a perder:
    /// sai de vez e o perfil vai para a fila de apagar. As outras (vinculadas
    /// ou de antes da 1.3.2, sem marca) vão para a lixeira com o perfil
    /// intacto. A lixeira não tem teto: nenhuma remoção nova tira dela uma
    /// conta removida antes; só o prazo (`purge_trash`) tira.
    pub fn remove_account(&mut self, id: &str, now: u64) -> Option<Removal> {
        if !is_extra_id(id) {
            return None;
        }
        let position = self.list.iter().position(|a| a.id == id)?;
        let account = self.list.remove(position);
        if account.fresh && !account.linked {
            self.pending_removal.push(account.id);
            return Some(Removal::Discarded);
        }
        let active = self.active == id;
        self.trash.retain(|r| r.account.id != id);
        self.trash.push(Removed {
            account,
            removed_at: now,
            position,
            active,
        });
        Some(Removal::Trashed)
    }

    /// Devolve a conta da lixeira à lista, na posição de antes (ou no fim, se
    /// a lista encolheu), com a sessão de antes.
    pub fn restore(&mut self, id: &str) -> Option<Removed> {
        let index = self.trash.iter().position(|r| r.account.id == id)?;
        let removed = self.trash.remove(index);
        let at = removed.position.clamp(1, self.list.len());
        self.list.insert(at, removed.account.clone());
        Some(removed)
    }

    /// Esvazia da lixeira o que passou de `TRASH_SECS`: o perfil vai para a
    /// fila de apagar. Remoção datada no futuro (relógio do Windows que
    /// voltou) passa a contar de agora. Verdadeiro se alguma saiu.
    pub fn purge_trash(&mut self, now: u64) -> bool {
        let before = self.trash.len();
        let mut expired = Vec::new();
        self.trash.retain_mut(|r| {
            r.removed_at = r.removed_at.min(now);
            let keep = now < r.removed_at.saturating_add(TRASH_SECS);
            if !keep {
                expired.push(r.account.id.clone());
            }
            keep
        });
        self.pending_removal.extend(expired);
        self.trash.len() != before
    }

    pub fn contains(&self, id: &str) -> bool {
        self.list.iter().any(|a| a.id == id)
    }

    /// Número exibido ("Conta 2"): a posição na lista, a partir de 1.
    pub fn number(&self, id: &str) -> Option<usize> {
        self.list.iter().position(|a| a.id == id).map(|i| i + 1)
    }

    /// Conta que o "Voltar" pode apagar sem perguntar: extra (nunca a
    /// principal), ainda na lista e nunca vinculada.
    pub fn can_discard(&self, id: &str) -> bool {
        is_extra_id(id) && self.list.iter().any(|a| a.id == id && a.fresh)
    }

    /// Conta adicionada que ainda espera o QR code, se houver: só a última da
    /// lista (a mais recente). Uma conta nova mais antiga que tenha ficado com
    /// a marca por engano não é reaberta pelo "+ WhatsApp" para sempre.
    pub fn waiting_link(&self) -> Option<&str> {
        self.list
            .last()
            .filter(|a| a.fresh && is_extra_id(&a.id))
            .map(|a| a.id.as_str())
    }

    /// Para onde o "Voltar" da tela do QR code da conta `own` leva. Destino
    /// útil é outra conta que não seja nova e que não esteja ela mesma no QR
    /// code agora. Primeiro a conta de onde se veio; depois a principal;
    /// depois a extra mais recente, de preferência uma que mostrou foto
    /// (logada). Uma extra sem destino útil volta mesmo assim para a
    /// principal: a conta nova precisa de saída. A principal só tem "Voltar"
    /// com um destino útil (principal deslogada com outra conta vinculada); o
    /// "Voltar" dela nunca apaga nada. Conta fora da lista: `None`.
    pub fn back_target(
        &self,
        own: &str,
        previous: Option<&str>,
        session: &Session,
    ) -> Option<String> {
        if !self.contains(own) {
            return None;
        }
        let usable = |id: &str| {
            id != own
                && !session.offline.contains(id)
                && self.list.iter().any(|a| a.id == id && !a.fresh)
        };
        if let Some(came_from) = previous.filter(|p| usable(p)) {
            return Some(came_from.to_string());
        }
        if usable(MAIN_ID) {
            return Some(MAIN_ID.to_string());
        }
        let extras = || {
            self.list
                .iter()
                .rev()
                .filter(|a| a.id != MAIN_ID && usable(&a.id))
        };
        let extra = extras()
            .find(|a| !a.photo.is_empty() || session.live.contains_key(&a.id))
            .or_else(|| extras().next())
            .map(|a| a.id.clone());
        extra.or_else(|| (own != MAIN_ID).then(|| MAIN_ID.to_string()))
    }

    /// Pares (cópia, original) de contas logadas no mesmo WhatsApp, pela foto
    /// informada nesta execução. A original é a que veio antes na lista (a
    /// principal sempre fica). Foto gravada de uma conta que caiu no QR code
    /// não entra: só a página logada informa foto.
    pub fn duplicates(&self, session: &Session) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (i, account) in self.list.iter().enumerate() {
            let Some(own) = session.key(&account.id) else {
                continue;
            };
            if let Some(original) = self.list[..i]
                .iter()
                .find(|other| session.key(&other.id) == Some(own))
            {
                out.push((account.id.clone(), original.id.clone()));
            }
        }
        out
    }

    /// O que a página de uma conta recebe para desenhar as fotos na barra e,
    /// na tela do QR code, o "Voltar" (`back`: a conta para onde ele leva).
    /// Conta no QR code vai sem foto; `same`: é o mesmo WhatsApp desta janela
    /// (a barra não a mostra como se fosse outra conta).
    pub fn for_page(
        &self,
        own: &str,
        unread: &HashMap<String, u32>,
        previous: Option<&str>,
        session: &Session,
    ) -> serde_json::Value {
        let own_key = session.key(own);
        let same = |id: &str| id != own && own_key.is_some() && session.key(id) == own_key;
        let list: Vec<_> = self
            .list
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let offline = session.offline.contains(&a.id);
                json!({
                    "id": a.id,
                    "n": i + 1,
                    "photo": if offline { "" } else { a.photo.as_str() },
                    "fresh": a.fresh,
                    "linked": a.linked,
                    "offline": offline,
                    "same": same(&a.id),
                    "unread": unread.get(&a.id).copied().unwrap_or(0),
                })
            })
            .collect();
        let back = self.back_target(own, previous, session);
        // Lixeira, a mais recente primeiro (horários em ms, para a página).
        let trash: Vec<_> = self
            .trash
            .iter()
            .rev()
            .map(|r| {
                json!({
                    "id": r.account.id,
                    "photo": r.account.photo,
                    "removedAt": r.removed_at.saturating_mul(1000),
                    "until": r.removed_at.saturating_add(TRASH_SECS).saturating_mul(1000),
                })
            })
            .collect();
        json!({ "wl": "accounts", "self": own, "list": list, "back": back, "trash": trash })
    }
}

// ------------------------------------------------------------------ estado

pub struct State {
    path: Option<PathBuf>,
    data: Mutex<Accounts>,
    unread: Mutex<HashMap<String, u32>>,
    /// Criação de janelas em série: o mesmo rótulo não pode nascer duas vezes.
    creating: Mutex<()>,
    /// Modo apresentação: vale para todas as contas, só nesta sessão.
    presenting: AtomicBool,
    /// Conta que estava na frente antes da atual: destino do "Voltar".
    previous: Mutex<Option<String>>,
    session: Mutex<Session>,
}

impl State {
    pub fn load(path: Option<PathBuf>) -> Self {
        let data = path.as_deref().map(read_file).unwrap_or_default();
        Self {
            path,
            data: Mutex::new(data),
            unread: Mutex::default(),
            creating: Mutex::default(),
            presenting: AtomicBool::new(false),
            previous: Mutex::default(),
            session: Mutex::default(),
        }
    }

    pub fn get(&self) -> Accounts {
        self.data.lock().map(|d| d.clone()).unwrap_or_default()
    }

    pub fn active(&self) -> String {
        self.data
            .lock()
            .map(|d| d.active.clone())
            .unwrap_or_else(|_| MAIN_ID.into())
    }

    /// Altera a lista e grava em disco se algo mudou.
    pub fn update(&self, change: impl FnOnce(&mut Accounts)) {
        let Ok(mut current) = self.data.lock() else {
            return;
        };
        let mut next = current.clone();
        change(&mut next);
        let next = next.sanitized();
        if next == *current {
            return;
        }
        *current = next;
        if let Some(path) = &self.path {
            if let Err(error) = settings::write_file(path, &*current) {
                eprintln!("falha ao salvar as contas: {error}");
            }
        }
    }

    /// Guarda a contagem de não lidas de uma conta. Verdadeiro se mudou.
    pub fn set_unread(&self, id: &str, count: u32) -> bool {
        let Ok(mut unread) = self.unread.lock() else {
            return false;
        };
        unread.insert(id.to_string(), count) != Some(count)
    }

    pub fn forget_unread(&self, id: &str) {
        if let Ok(mut unread) = self.unread.lock() {
            unread.remove(id);
        }
    }

    /// Não lidas somando todas as contas (bandeja e barra de tarefas). O
    /// mesmo WhatsApp aberto em duas contas conta uma vez só.
    pub fn total_unread(&self) -> u32 {
        let copies: HashSet<String> = self
            .get()
            .duplicates(&self.session())
            .into_iter()
            .map(|(copy, _)| copy)
            .collect();
        self.unread
            .lock()
            .map(|u| {
                u.iter()
                    .filter(|(id, _)| !copies.contains(*id))
                    .fold(0u32, |sum, (_, n)| sum.saturating_add(*n))
            })
            .unwrap_or(0)
    }

    pub fn session(&self) -> Session {
        self.session.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Altera o estado desta execução. Verdadeiro se algo mudou.
    fn change_session(&self, change: impl FnOnce(&mut Session) -> bool) -> bool {
        self.session
            .lock()
            .map(|mut s| change(&mut s))
            .unwrap_or(false)
    }

    /// A página da conta está logada e mostra esta foto.
    fn set_live(&self, id: &str, key: String) -> bool {
        self.change_session(|s| {
            let online = s.offline.remove(id);
            s.live.insert(id.to_string(), key.clone()) != Some(key) || online
        })
    }

    /// A página da conta está logada (ainda sem foto, talvez).
    fn set_online(&self, id: &str) -> bool {
        self.change_session(|s| s.offline.remove(id))
    }

    /// A página da conta caiu no QR code: a foto dela deixa de valer.
    fn set_offline(&self, id: &str) -> bool {
        self.change_session(|s| {
            let gone = s.live.remove(id).is_some();
            s.offline.insert(id.to_string()) || gone
        })
    }

    pub fn presenting(&self) -> bool {
        self.presenting.load(Ordering::SeqCst)
    }

    pub fn set_presenting(&self, on: bool) {
        self.presenting.store(on, Ordering::SeqCst);
    }

    fn previous(&self) -> Option<String> {
        self.previous.lock().ok().and_then(|p| p.clone())
    }

    /// Torna `id` a conta da frente, lembrando de onde se veio.
    fn set_active(&self, id: &str) {
        let before = self.active();
        if before != id {
            if let Ok(mut previous) = self.previous.lock() {
                *previous = Some(before);
            }
        }
        self.update(|a| a.active = id.to_string());
    }

    /// Tira da lista a conta nunca vinculada, numa única alteração: se ela
    /// acabou de ser vinculada (ou não pode ser descartada por outro motivo),
    /// nada muda. O perfil vai para a fila de apagar. Verdadeiro se saiu.
    fn discard_unlinked(&self, id: &str) -> bool {
        let mut discarded = false;
        self.update(|a| {
            if a.can_discard(id) {
                a.list.retain(|account| account.id != id);
                a.pending_removal.push(id.to_string());
                discarded = true;
            }
        });
        discarded
    }

    fn back_target(&self, own: &str) -> Option<String> {
        self.get()
            .back_target(own, self.previous().as_deref(), &self.session())
    }

    fn page_message(&self, own: &str) -> serde_json::Value {
        let unread = self.unread.lock().map(|u| u.clone()).unwrap_or_default();
        self.get()
            .for_page(own, &unread, self.previous().as_deref(), &self.session())
    }
}

fn read_file(path: &Path) -> Accounts {
    let Ok(text) = fs::read_to_string(path) else {
        return Accounts::default();
    };
    match serde_json::from_str::<Accounts>(&text) {
        Ok(accounts) => accounts.sanitized(),
        Err(error) => {
            eprintln!("lista de contas corrompida ({error}); só a principal fica");
            let _ = fs::rename(path, path.with_extension("json.bad"));
            Accounts::default()
        }
    }
}

// --------------------------------------------------------------- perguntas

/// Pergunta de remover uma conta: "Manter" tem o foco e é o Esc; o botão
/// de perigo diz qual conta sai. A remoção vai para a lixeira (`TRASH_DAYS`);
/// conta nunca vinculada (`fresh`) sai de vez, e o texto diz isso.
pub fn removal_question(number: usize, fresh: bool) -> Question {
    let text = if fresh {
        "Esta conta ainda não foi conectada a um WhatsApp (o QR code não foi \
         lido). Ela sai da lista deste computador; as outras não mudam."
            .to_string()
    } else {
        format!(
            "A conta sai da lista e para de receber mensagens neste computador; as \
             outras não mudam. Por {TRASH_DAYS} dias dá para desfazer, no aviso que \
             aparece em seguida ou nas Configurações. Depois, a sessão é apagada.\n\n\
             Para o celular também esquecer este computador, antes abra a conta e use \
             ⋮ > Desconectar."
        )
    };
    Question {
        kind: "warning",
        title: format!("Remover a Conta {number}?"),
        text,
        buttons: vec![
            Button::new("keep", "Manter", ""),
            Button::new("remove", format!("Remover Conta {number}"), STYLE_DANGER),
        ],
        safe: "keep".into(),
        focus: "keep".into(),
        hidden_ttl_ms: Some(ACCOUNT_QUESTION_HIDDEN_MS),
        ..Question::default()
    }
}

/// Pergunta da conta repetida (o mesmo número conectado duas vezes).
pub fn duplicate_question(copy: usize, original: usize) -> Question {
    Question {
        kind: "warning",
        title: format!("A Conta {copy} é o mesmo WhatsApp da Conta {original}"),
        text: format!(
            "O mesmo número foi conectado duas vezes neste computador, e as duas \
             sessões ficam abertas: mesma foto, mensagens e notificações em dobro.\n\n\
             Remover a Conta {copy} deste computador? A Conta {original} continua como está. \
             Depois, no celular, em Dispositivos conectados, desconecte o aparelho que sobrar."
        ),
        buttons: vec![
            Button::new("keep", "Manter as duas", ""),
            Button::new("remove", format!("Remover Conta {copy}"), STYLE_DANGER),
        ],
        safe: "keep".into(),
        focus: "keep".into(),
        hidden_ttl_ms: Some(ACCOUNT_QUESTION_HIDDEN_MS),
        ..Question::default()
    }
}

/// Aviso de WebView2 antigo demais para separar as sessões (um botão só).
pub fn isolation_notice() -> Question {
    Question {
        kind: "info",
        title: "Não foi possível abrir outra conta".into(),
        text: "O Microsoft Edge WebView2 Runtime deste computador é antigo demais \
               para separar as sessões.\n\n\
               Atualize o Windows (ou o WebView2 Runtime) e tente de novo."
            .into(),
        buttons: vec![Button::new("ok", "Entendi", STYLE_PRIMARY)],
        safe: "ok".into(),
        focus: "ok".into(),
        hidden_ttl_ms: Some(ACCOUNT_QUESTION_HIDDEN_MS),
        ..Question::default()
    }
}

// ----------------------------------------------------------------- janelas

pub fn window<R: Runtime>(app: &AppHandle<R>, id: &str) -> Option<WebviewWindow<R>> {
    app.get_webview_window(&label_for(id))
}

/// Janela da conta em foco.
pub fn active_window<R: Runtime>(app: &AppHandle<R>) -> Option<WebviewWindow<R>> {
    window(app, &app.state::<State>().active())
}

/// Janelas de todas as contas abertas.
pub fn windows<R: Runtime>(app: &AppHandle<R>) -> Vec<WebviewWindow<R>> {
    app.webview_windows()
        .into_values()
        .filter(|w| id_for_label(w.label()).is_some())
        .collect()
}

/// Janela da conta, criada escondida se ainda não existir. Não chamar da
/// thread principal com o app rodando (a webview nasceria em branco).
fn ensure_window(app: &AppHandle, id: &str) -> Option<WebviewWindow> {
    let state = app.state::<State>();
    let _creating = state.creating.lock().ok()?;
    if let Some(window) = window(app, id) {
        return Some(window);
    }
    match crate::create_account_window(app, id, false) {
        Ok(window) => Some(window),
        Err(error) => {
            eprintln!("falha ao abrir a janela da conta: {error}");
            None
        }
    }
}

/// Abre as outras contas em segundo plano, uma de cada vez, esvazia da
/// lixeira o que venceu e termina de apagar perfis de contas removidas. A
/// lixeira é conferida de novo a cada hora com o app aberto.
pub fn open_others_later(app: &AppHandle) {
    let checker = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(TRASH_CHECK);
        if purge_trash(&checker) {
            delete_pending_profiles(&checker);
            broadcast(&checker);
        }
    });
    let app = app.clone();
    std::thread::spawn(move || {
        purge_trash(&app);
        delete_pending_profiles(&app);
        for account in app.state::<State>().get().list {
            if window(&app, &account.id).is_some() {
                continue;
            }
            std::thread::sleep(STAGGER);
            if !app.state::<State>().get().contains(&account.id) {
                continue;
            }
            if let Some(window) = ensure_window(&app, &account.id) {
                if app.state::<State>().active() != account.id {
                    memory::park(&window);
                }
            }
        }
    });
}

/// Traz a conta para a frente no lugar da atual. Chamar fora da thread principal.
pub fn switch_to(app: &AppHandle, id: &str) {
    let state = app.state::<State>();
    if !state.get().contains(id) {
        return;
    }
    if app.state::<lock::LockState>().is_locked() {
        crate::show_main(app);
        return;
    }
    let Some(to) = ensure_window(app, id) else {
        return;
    };
    let from = active_window(app).filter(|w| w.label() != to.label());
    state.set_active(id);

    // A janela que entra assume a posição e o tamanho da que sai.
    let geometry = from.as_ref().and_then(|w| {
        let maximized = w.is_maximized().unwrap_or(false);
        Some((maximized, w.outer_position().ok()?, w.inner_size().ok()?))
    });
    let to_maximized = to.is_maximized().unwrap_or(false);
    if let Some((false, position, size)) = geometry {
        if !to_maximized {
            let _ = to.set_position(position);
            let _ = to.set_size(size);
        }
    }
    let _ = to.set_zoom(app.state::<settings::Store>().get().zoom);
    crate::show_main(app);
    match geometry {
        Some((true, ..)) => {
            let _ = to.maximize();
        }
        Some((false, position, size)) if to_maximized => {
            let _ = to.unmaximize();
            let _ = to.set_position(position);
            let _ = to.set_size(size);
        }
        _ => {}
    }
    prompt::window_shown(app, to.label());
    if let Some(from) = from {
        let _ = from.hide();
        memory::park(&from);
        // Pergunta de conta deixada lá tem prazo (ACCOUNT_QUESTION_HIDDEN_MS).
        prompt::window_hidden(app, from.label());
    }
    broadcast(app);
}

/// Conta nova: perfil novo, QR code na frente. Se já há uma conta adicionada
/// esperando o QR code, ela volta para a frente em vez de nascer outra (perfis
/// abandonados no QR code não se acumulam).
pub fn add(app: &AppHandle) {
    if app.state::<lock::LockState>().is_locked() {
        return;
    }
    let state = app.state::<State>();
    let waiting = state.get().waiting_link().map(str::to_string);
    let id = waiting.unwrap_or_else(|| {
        let id = id_from_bytes(&lock::random_bytes::<16>());
        state.update(|a| {
            a.list.push(Account {
                id: id.clone(),
                fresh: true,
                ..Account::default()
            })
        });
        id
    });
    switch_to(app, &id);
}

/// "Voltar" na tela do QR code da conta `own` (a da janela que pediu, nunca
/// um id vindo da página). Leva de volta à conta anterior. Se `own` foi
/// adicionada e nunca vinculada, ela sai: janela fechada, fora da lista e o
/// perfil apagado em seguida (ou na próxima abertura, se o WebView2 ainda o
/// prender). A principal, contas já vinculadas e contas de antes da 1.3.1
/// sem marca nenhuma nunca são apagadas aqui: só ficam para trás.
pub fn go_back(app: &AppHandle, own: &str) {
    if app.state::<lock::LockState>().is_locked() {
        return;
    }
    let state = app.state::<State>();
    let Some(target) = state.back_target(own) else {
        return;
    };
    if state.active() == own {
        switch_to(app, &target);
        // A troca não aconteceu (app bloqueado no meio do caminho, janela do
        // destino que não abriu): a janela visível fica, nada é apagado e o
        // botão da página volta a responder sozinho.
        if state.active() == own {
            return;
        }
    }
    // "Nunca vinculada" é conferido no mesmo passo que a tira da lista, para
    // não apagar uma conta que a página já deu como vinculada. Não cobre um
    // QR code lido no último instante, antes de a lista de conversas aparecer:
    // aí a sessão neste computador é apagada e o celular pode continuar
    // listando este aparelho até ser desconectado por lá.
    if state.discard_unlinked(own) {
        forget(app, own);
        delete_pending_profiles(app);
    }
}

/// A página da conta mostrou a barra de ícones ou a lista de conversas: o QR
/// code foi lido e ela deixa de ser descartável pelo "Voltar".
pub fn mark_linked(app: &AppHandle, label: &str) {
    let Some(id) = id_for_label(label) else {
        return;
    };
    let state = app.state::<State>();
    let mut changed = state.set_online(id);
    state.update(|a| {
        if let Some(account) = a.list.iter_mut().find(|a| a.id == id && !a.linked) {
            account.linked = true;
            account.fresh = false;
            changed = true;
        }
    });
    if changed {
        broadcast(app);
    }
}

/// A página da conta está no QR code (sem login): a foto gravada é de uma
/// sessão que não existe mais e sai, nesta janela e na barra das outras. A
/// marca de vinculada fica, e a conta continua na lista.
pub fn mark_unlinked(app: &AppHandle, label: &str) {
    let Some(id) = id_for_label(label) else {
        return;
    };
    let state = app.state::<State>();
    let mut changed = state.set_offline(id);
    state.update(|a| {
        if let Some(account) = a
            .list
            .iter_mut()
            .find(|a| a.id == id && !a.photo.is_empty())
        {
            account.photo.clear();
            changed = true;
        }
    });
    if changed {
        crate::refresh_unread(app);
        broadcast(app);
    }
}

/// Pergunta de remoção aberta para uma conta.
struct Asking {
    account: String,
    turn: u64,
    /// Id da pergunta (vazio enquanto ela é criada).
    question: String,
    /// Janela do pop-up; `None` = caixa do Windows.
    label: Option<String>,
}

static ASKING: Mutex<Vec<Asking>> = Mutex::new(Vec::new());
static TURN: AtomicU64 = AtomicU64::new(0);

fn asking() -> std::sync::MutexGuard<'static, Vec<Asking>> {
    ASKING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Remove uma conta extra deste computador (para a lixeira; a nunca
/// vinculada sai de vez), depois de
/// "Remover" no pop-up mostrado na janela que pediu (`from`). Chamar fora da
/// thread principal. Uma pergunta por conta de cada vez: pedido repetido na
/// mesma janela não cria outra. Pedido vindo de outra janela (a do pop-up
/// ficou escondida pela troca de conta) tira a pergunta antiga ("Manter") e
/// pergunta de novo aqui.
pub fn remove(app: &AppHandle, id: &str, from: &str) {
    let state = app.state::<State>();
    let accounts = state.get();
    let Some(number) = accounts.number(id).filter(|_| is_extra_id(id)) else {
        return;
    };
    // Só muda o texto: quem decide entre lixeira e apagar é `remove_account`,
    // no momento da remoção.
    let fresh = accounts.can_discard(id);
    if app.state::<lock::LockState>().is_locked() {
        return;
    }
    let previous = asking()
        .iter()
        .find(|a| a.account == id)
        .map(|a| (a.question.clone(), a.label.clone()));
    if let Some((question, label)) = previous {
        let elsewhere = label.is_some_and(|l| l != from);
        if !elsewhere || question.is_empty() {
            return;
        }
        // Resolve na hora com "Manter": a função abaixo tira a entrada.
        prompt::dismiss(app, &question);
        if asking().iter().any(|a| a.account == id) {
            return;
        }
    }
    let turn = TURN.fetch_add(1, Ordering::SeqCst);
    asking().push(Asking {
        account: id.to_string(),
        turn,
        question: String::new(),
        label: None,
    });
    let (handle, account, asked_from) = (app.clone(), id.to_string(), from.to_string());
    let (question, label) = prompt::ask_account(
        app,
        Some(from),
        removal_question(number, fresh),
        Box::new(move |_, outcome| {
            asking().retain(|a| a.turn != turn);
            if outcome.choice != "remove" {
                return;
            }
            // Pode ter vindo da thread da interface: a troca de janela não.
            std::thread::spawn(move || {
                let state = handle.state::<State>();
                // Confere de novo: o pop-up pode ter ficado aberto enquanto
                // algo mudou.
                if handle.state::<lock::LockState>().is_locked()
                    || state.get().number(&account) != Some(number)
                {
                    return;
                }
                remove_now(&handle, &account, MAIN_ID, Some(&asked_from));
            });
        }),
    );
    if let Some(entry) = asking().iter_mut().find(|a| a.turn == turn) {
        entry.question = question;
        entry.label = label;
    }
}

/// Remove a conta já confirmada: janela fechada, conta na lixeira (o perfil
/// fica) e aviso com "Desfazer" na janela que pediu (ou na da frente). Conta
/// nunca vinculada sai de vez: o perfil é apagado e o aviso vem sem
/// "Desfazer". Se ela estava na frente, `instead` entra.
fn remove_now(app: &AppHandle, id: &str, instead: &str, from: Option<&str>) {
    let state = app.state::<State>();
    let Some(number) = state.get().number(id) else {
        return;
    };
    if state.active() == id {
        switch_to(app, instead);
    }
    let now = now_secs();
    let mut removal = None;
    forget_with(app, id, |a| removal = a.remove_account(id, now));
    let Some(removal) = removal else {
        return;
    };
    if removal == Removal::Discarded {
        delete_pending_profiles(app);
    }
    let undo = removal == Removal::Trashed;
    let own = label_for(id);
    let target = from
        .filter(|label| *label != own)
        .and_then(|label| app.get_webview_window(label))
        .or_else(|| active_window(app));
    if let Some(window) = target {
        bridge::post_to(
            &window,
            json!({ "wl": "accountRemoved", "id": id, "n": number, "days": TRASH_DAYS, "undo": undo }),
        );
    }
}

/// "Desfazer" do aviso de remoção, ou "Restaurar" nas Configurações: a conta
/// volta da lixeira para a lista, na posição de antes, com a sessão de antes.
/// Se ela era a da frente, volta para a frente. Chamar fora da thread
/// principal. Qualquer script da página pode pedir isto: só devolve.
pub fn restore(app: &AppHandle, id: &str, from: &str) {
    if !is_extra_id(id) || app.state::<lock::LockState>().is_locked() {
        return;
    }
    let state = app.state::<State>();
    let mut restored = None;
    state.update(|a| restored = a.restore(id));
    let Some(removed) = restored else {
        return;
    };
    if removed.active {
        switch_to(app, id);
    } else {
        broadcast(app);
        if let Some(window) = ensure_window(app, id) {
            memory::park(&window);
        }
    }
    let number = state.get().number(id);
    let target = app
        .get_webview_window(from)
        .filter(|w| w.is_visible().unwrap_or(false))
        .or_else(|| active_window(app));
    if let (Some(window), Some(n)) = (target, number) {
        bridge::post_to(
            &window,
            json!({ "wl": "accountRestored", "id": id, "n": n }),
        );
    }
}

/// Esvazia da lixeira o que venceu (o perfil vai para a fila de apagar).
fn purge_trash(app: &AppHandle) -> bool {
    let mut purged = false;
    app.state::<State>()
        .update(|a| purged = a.purge_trash(now_secs()));
    purged
}

/// Oferece remover cada conta que é cópia de outra (o mesmo número vinculado
/// duas vezes), uma vez por execução, num pop-up na janela da frente. Nunca
/// a principal: a cópia é sempre a que entrou depois.
fn offer_duplicate_removal(app: &AppHandle) {
    let state = app.state::<State>();
    if app.state::<lock::LockState>().is_locked() {
        return;
    }
    let accounts = state.get();
    for (copy, original) in accounts.duplicates(&state.session()) {
        if !is_extra_id(&copy) || !state.change_session(|s| s.offered.insert(copy.clone())) {
            continue;
        }
        let (Some(n), Some(m)) = (accounts.number(&copy), accounts.number(&original)) else {
            continue;
        };
        let app = app.clone();
        std::thread::spawn(move || {
            let outcome = prompt::ask_blocking(&app, None, duplicate_question(n, m));
            if outcome.choice != "remove" {
                return;
            }
            let state = app.state::<State>();
            // Confere de novo: o pop-up pode ter ficado aberto enquanto algo mudou.
            let still = state
                .get()
                .duplicates(&state.session())
                .contains(&(copy.clone(), original.clone()));
            if still && !app.state::<lock::LockState>().is_locked() {
                remove_now(&app, &copy, &original, None);
            }
        });
    }
}

/// Fecha a janela e tira a conta da lista (o perfil fica para depois).
fn forget(app: &AppHandle, id: &str) {
    forget_with(app, id, |a| a.list.retain(|account| account.id != id));
}

/// Fecha a janela e tira a conta da lista com `change` (sem a conta na
/// lista, nada do que ela informou nesta execução vale mais).
fn forget_with(app: &AppHandle, id: &str, change: impl FnOnce(&mut Accounts)) {
    if let Some(window) = window(app, id) {
        let _ = window.destroy();
    }
    let state = app.state::<State>();
    state.update(change);
    state.forget_unread(id);
    state.change_session(|s| {
        s.live.remove(id);
        s.offline.remove(id);
        true
    });
    crate::refresh_unread(app);
    broadcast(app);
}

/// Apaga em segundo plano os perfis de contas removidas.
fn delete_pending_profiles(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        for _ in 0..REMOVE_TRIES {
            let pending = app.state::<State>().get().pending_removal;
            if pending.is_empty() {
                return;
            }
            std::thread::sleep(REMOVE_WAIT);
            for id in pending {
                let Some(profile) = profile_for(&id) else {
                    continue;
                };
                match tauri::async_runtime::block_on(app.remove_profile(profile)) {
                    Ok(()) => app
                        .state::<State>()
                        .update(|a| a.pending_removal.retain(|other| *other != id)),
                    Err(error) => eprintln!("perfil da conta removida ainda em uso: {error}"),
                }
            }
        }
    });
}

/// A página da conta mostrou a foto de perfil (só a página logada mostra).
/// A foto vai para a conta da janela que a informou, nunca para um id vindo
/// da página.
pub fn set_photo(app: &AppHandle, label: &str, photo: &str) {
    let Some(id) = id_for_label(label) else {
        return;
    };
    let Some(key) = photo_key(photo) else {
        return;
    };
    let state = app.state::<State>();
    if !state.get().contains(id) {
        return;
    }
    let live_changed = state.set_live(id, key);
    let mut changed = live_changed;
    state.update(|a| {
        if let Some(account) = a.list.iter_mut().find(|account| account.id == id) {
            changed |= account.photo != photo || account.fresh || !account.linked;
            account.photo = photo.to_string();
            account.fresh = false;
            account.linked = true;
        }
    });
    if changed {
        crate::refresh_unread(app);
        broadcast(app);
    }
    if live_changed {
        offer_duplicate_removal(app);
    }
}

/// Manda a lista de contas a uma janela.
pub fn post_list<R: Runtime>(window: &WebviewWindow<R>) {
    if let Some(id) = id_for_label(window.label()) {
        let message = window.state::<State>().page_message(id);
        bridge::post_to(window, message);
    }
}

/// Manda a lista de contas a todas as janelas, cada uma sabendo qual é ela.
pub fn broadcast<R: Runtime>(app: &AppHandle<R>) {
    for window in windows(app) {
        post_list(&window);
    }
}

// ---------------------------------------------------------- isolamento

/// Conta extra: a janela nasce em `about:blank` e só vai ao WhatsApp depois
/// de confirmar que a webview está mesmo no perfil da conta. WebView2 Runtime
/// antigo (anterior ao 101) ignora o perfil e abriria a sessão da principal.
pub fn open_when_isolated(window: &WebviewWindow, id: &str) -> tauri::Result<()> {
    let expected = id.to_string();
    let target = window.clone();
    window.with_webview(move |platform| {
        let controller = platform.controller();
        // SAFETY: chamadas COM feitas na thread da própria webview.
        let result = unsafe {
            match profile_name(&controller) {
                Ok(name) if name.eq_ignore_ascii_case(&expected) => {
                    let url: Vec<u16> =
                        origin::WHATSAPP_URL.encode_utf16().chain(Some(0)).collect();
                    controller
                        .CoreWebView2()
                        .and_then(|webview| webview.Navigate(PCWSTR(url.as_ptr())))
                }
                _ => {
                    let app = target.app_handle().clone();
                    std::thread::spawn(move || isolation_failed(&app, &expected));
                    Ok(())
                }
            }
        };
        if let Err(error) = result {
            eprintln!("falha ao abrir a conta: {error}");
        }
    })
}

unsafe fn profile_name(controller: &ICoreWebView2Controller) -> windows_core::Result<String> {
    unsafe {
        let webview = controller.CoreWebView2()?.cast::<ICoreWebView2_13>()?;
        let mut name = PWSTR::null();
        webview.Profile()?.ProfileName(&mut name)?;
        Ok(take_pwstr(name))
    }
}

fn isolation_failed(app: &AppHandle, id: &str) {
    eprintln!("perfil separado indisponível; conta extra cancelada");
    if app.state::<State>().active() == id {
        switch_to(app, MAIN_ID);
    }
    // Nenhum perfil novo foi criado: só a janela e a entrada na lista saem.
    forget(app, id);
    // Aviso na janela da frente (a da conta extra nunca saiu do about:blank).
    prompt::notify(app, isolation_notice());
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "0123456789abcdef0123456789abcdef";
    const B: &str = "fedcba9876543210fedcba9876543210";

    fn extra(id: &str) -> Account {
        Account {
            id: id.into(),
            ..Account::default()
        }
    }

    fn fresh(id: &str) -> Account {
        Account {
            fresh: true,
            ..extra(id)
        }
    }

    #[test]
    fn rotulos_e_perfis() {
        assert_eq!(label_for(MAIN_ID), crate::MAIN_WINDOW);
        assert_eq!(id_for_label(crate::MAIN_WINDOW), Some(MAIN_ID));
        assert_eq!(id_for_label(&label_for(A)), Some(A));
        assert_eq!(id_for_label("lock"), None);
        assert_eq!(id_for_label("popup-1"), None);
        assert_eq!(id_for_label("conta-xyz"), None);
        // A principal fica no perfil padrão; a extra, no perfil do próprio id.
        assert_eq!(profile_for(MAIN_ID), None);
        let profile = profile_for(A).unwrap();
        assert_eq!(id_from_bytes(&profile), A);
        assert!(!is_extra_id(&A.to_uppercase()));
        assert!(!is_extra_id(&A[1..]));
        assert!(profile_for("+123456789abcdef0123456789abcdef").is_none());
    }

    #[test]
    fn so_fotos_do_whatsapp() {
        assert!(is_photo_url(
            "https://pps.whatsapp.net/v/t61.24694-24/1_n.jpg?ccb=11-4&oh=01&oe=6"
        ));
        for url in [
            "",
            "http://pps.whatsapp.net/a.jpg",
            "https://pps.whatsapp.net.evil.example/a.jpg",
            "https://evil.example/?u=pps.whatsapp.net",
            "https://user@pps.whatsapp.net/a.jpg",
            "https://pps.whatsapp.net:8443/a.jpg",
            "blob:https://web.whatsapp.com/abc",
            "data:image/png;base64,AAAA",
        ] {
            assert!(!is_photo_url(url), "deveria recusar {url:?}");
        }
        let long = format!("https://pps.whatsapp.net/{}", "a".repeat(MAX_PHOTO_LEN));
        assert!(!is_photo_url(&long));
    }

    #[test]
    fn lista_e_corrigida() {
        let accounts = Accounts {
            list: vec![
                extra(A),
                Account {
                    id: MAIN_ID.into(),
                    photo: "https://pps.whatsapp.net/p.jpg".into(),
                    fresh: true,
                    ..Account::default()
                },
                extra(A),
                extra("invalida"),
                Account {
                    id: B.into(),
                    photo: "javascript:alert(1)".into(),
                    fresh: true,
                    ..Account::default()
                },
                extra(MAIN_ID),
            ],
            active: "sumiu".into(),
            pending_removal: vec![A.into(), "x".into(), "c".repeat(32), "c".repeat(32)],
            trash: Vec::new(),
        }
        .sanitized();
        let ids: Vec<_> = accounts.list.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, [MAIN_ID, A, B]);
        assert_eq!(accounts.list[0].photo, "https://pps.whatsapp.net/p.jpg");
        // A principal nunca é "nova", mesmo que o arquivo diga o contrário.
        assert!(!accounts.list[0].fresh);
        // Mostrou foto: foi vinculada.
        assert!(accounts.list[0].linked);
        assert!(accounts.list[2].photo.is_empty());
        assert!(accounts.list[2].fresh);
        assert!(!accounts.list[2].linked);
        assert_eq!(accounts.active, MAIN_ID);
        // Conta ainda na lista não pode ter o perfil apagado.
        assert_eq!(accounts.pending_removal, ["c".repeat(32)]);
        assert_eq!(accounts.number(B), Some(3));
        assert_eq!(Accounts::default().sanitized(), Accounts::default());
    }

    #[test]
    fn mensagem_para_a_pagina() {
        let accounts = Accounts {
            list: vec![extra(MAIN_ID), fresh(A)],
            active: A.into(),
            pending_removal: Vec::new(),
            trash: Vec::new(),
        };
        let unread = HashMap::from([(A.to_string(), 4)]);
        let none = Session::default();
        let page = accounts.for_page(MAIN_ID, &unread, None, &none);
        assert_eq!(page["wl"], "accounts");
        assert_eq!(page["self"], MAIN_ID);
        assert_eq!(page["list"][0]["unread"], 0);
        assert_eq!(page["list"][0]["fresh"], false);
        assert_eq!(page["list"][1]["id"], A);
        assert_eq!(page["list"][1]["n"], 2);
        assert_eq!(page["list"][1]["unread"], 4);
        assert_eq!(page["list"][1]["fresh"], true);
        assert_eq!(page["list"][1]["same"], false);
        // A principal só com uma conta nova (também no QR code) não tem para
        // onde voltar; a conta nova volta para a principal.
        assert!(page["back"].is_null());
        assert_eq!(accounts.for_page(A, &unread, None, &none)["back"], MAIN_ID);
    }

    #[test]
    fn so_conta_nova_nunca_vinculada_e_descartavel() {
        let accounts = Accounts {
            list: vec![fresh(MAIN_ID), extra(A), fresh(B)],
            active: B.into(),
            pending_removal: Vec::new(),
            trash: Vec::new(),
        };
        // Mesmo marcada (arquivo adulterado), a principal nunca é descartável.
        assert!(!accounts.can_discard(MAIN_ID));
        assert!(!accounts.can_discard(A), "conta já vinculada");
        assert!(accounts.can_discard(B));
        assert!(
            !accounts.can_discard(&"c".repeat(32)),
            "conta fora da lista"
        );
        assert!(!accounts.can_discard(""));
        assert_eq!(accounts.waiting_link(), Some(B));

        // O "+ WhatsApp" só reabre a conta nova se ela for a última da lista:
        // uma marca esquecida numa conta mais antiga não trava novas contas.
        let accounts = Accounts {
            list: vec![extra(MAIN_ID), fresh(A), extra(B)],
            ..Accounts::default()
        };
        assert!(accounts.can_discard(A));
        assert_eq!(accounts.waiting_link(), None);
        let accounts = Accounts {
            list: vec![fresh(MAIN_ID)],
            ..Accounts::default()
        };
        assert_eq!(accounts.waiting_link(), None, "a principal nunca espera QR");

        // Mostrou a foto de perfil: foi vinculada.
        let mut with_photo = fresh(B);
        with_photo.photo = "https://pps.whatsapp.net/b.jpg".into();
        let accounts = Accounts {
            list: vec![extra(MAIN_ID), with_photo],
            ..Accounts::default()
        }
        .sanitized();
        assert!(!accounts.can_discard(B));
        assert_eq!(accounts.waiting_link(), None);
    }

    #[test]
    fn voltar_tira_so_a_conta_nova() {
        let state = State::load(None);
        state.update(|a| {
            a.list.push(extra(A));
            a.list.push(fresh(B));
        });
        assert!(!state.discard_unlinked(MAIN_ID));
        assert!(!state.discard_unlinked(A));
        assert_eq!(state.get().list.len(), 3);
        assert!(state.get().pending_removal.is_empty());

        assert!(state.discard_unlinked(B));
        let after = state.get();
        let ids: Vec<_> = after.list.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, [MAIN_ID, A]);
        // O perfil fica na fila para apagar (agora ou na próxima abertura).
        assert_eq!(after.pending_removal, [B]);
        assert!(!state.discard_unlinked(B), "só uma vez");

        // Vinculada um instante antes do "Voltar": nada sai.
        state.update(|a| a.list.push(fresh(&"c".repeat(32))));
        state.update(|a| a.list[2].fresh = false);
        assert!(!state.discard_unlinked(&"c".repeat(32)));
        assert_eq!(state.get().list.len(), 3);
    }

    #[test]
    fn voltar_leva_a_conta_anterior() {
        let accounts = Accounts {
            list: vec![extra(MAIN_ID), extra(A), fresh(B)],
            active: B.into(),
            pending_removal: Vec::new(),
            trash: Vec::new(),
        };
        let none = Session::default();
        assert_eq!(accounts.back_target(B, Some(A), &none).as_deref(), Some(A));
        assert_eq!(
            accounts.back_target(B, Some(MAIN_ID), &none).as_deref(),
            Some(MAIN_ID)
        );
        // Sem origem, origem sumida ou a própria: a principal.
        assert_eq!(
            accounts.back_target(B, None, &none).as_deref(),
            Some(MAIN_ID)
        );
        let gone = "c".repeat(32);
        assert_eq!(
            accounts.back_target(B, Some(&gone), &none).as_deref(),
            Some(MAIN_ID)
        );
        assert_eq!(
            accounts.back_target(B, Some(B), &none).as_deref(),
            Some(MAIN_ID)
        );
        // Conta vinculada que caiu no QR code volta para a conta de onde veio.
        assert_eq!(
            accounts.back_target(A, Some(MAIN_ID), &none).as_deref(),
            Some(MAIN_ID)
        );
        assert_eq!(
            accounts.back_target(A, Some(B), &none).as_deref(),
            Some(MAIN_ID)
        );
        // Principal deslogada com outra conta vinculada: volta para ela
        // (veja principal_deslogada_volta_para_a_extra_vinculada).
        assert_eq!(
            accounts.back_target(MAIN_ID, Some(A), &none).as_deref(),
            Some(A)
        );
        // Conta fora da lista e principal sozinha: sem "Voltar".
        assert_eq!(accounts.back_target(&gone, Some(A), &none), None);
        assert_eq!(Accounts::default().back_target(MAIN_ID, None, &none), None);

        let state = State::load(None);
        state.update(|a| a.list.push(extra(A)));
        state.set_active(A);
        state.set_active(A);
        assert_eq!(state.previous().as_deref(), Some(MAIN_ID));
        state.set_active(MAIN_ID);
        assert_eq!(state.previous().as_deref(), Some(A));
    }

    #[test]
    fn principal_deslogada_volta_para_a_extra_vinculada() {
        let photo = "https://pps.whatsapp.net/v/a.jpg";
        let with_photo = |id: &str| Account {
            photo: photo.into(),
            ..extra(id)
        };
        let accounts = Accounts {
            list: vec![extra(MAIN_ID), with_photo(A), extra(B)],
            active: MAIN_ID.into(),
            pending_removal: Vec::new(),
            trash: Vec::new(),
        }
        .sanitized();
        let none = Session::default();
        // De onde se veio, se vinculada; senão a extra com foto mais recente.
        assert_eq!(
            accounts.back_target(MAIN_ID, Some(B), &none).as_deref(),
            Some(B)
        );
        assert_eq!(
            accounts.back_target(MAIN_ID, None, &none).as_deref(),
            Some(A)
        );
        assert_eq!(
            accounts
                .back_target(MAIN_ID, Some(MAIN_ID), &none)
                .as_deref(),
            Some(A)
        );
        // Só uma extra antiga sem foto: ainda é saída para a principal.
        let old = Accounts {
            list: vec![extra(MAIN_ID), extra(B)],
            ..accounts.clone()
        };
        assert_eq!(old.back_target(MAIN_ID, None, &none).as_deref(), Some(B));
        // Só uma conta nova esperando o QR code: a principal fica sem "Voltar".
        let only_new = Accounts {
            list: vec![extra(MAIN_ID), fresh(B)],
            ..accounts.clone()
        };
        assert_eq!(only_new.back_target(MAIN_ID, Some(B), &none), None);
        // O "Voltar" da principal nunca apaga nada.
        assert!(!accounts.can_discard(MAIN_ID));
        let message = accounts.for_page(MAIN_ID, &HashMap::new(), None, &none);
        assert_eq!(message["back"], A);
    }

    #[test]
    fn voltar_nao_leva_a_outra_conta_no_qr_code() {
        let accounts = Accounts {
            list: vec![extra(MAIN_ID), extra(A), extra(B), fresh(&"c".repeat(32))],
            ..Accounts::default()
        };
        let c = "c".repeat(32);
        let mut session = Session::default();
        session.offline.insert(A.into());
        // A conta de onde se veio também caiu no QR code: vai para a principal.
        assert_eq!(
            accounts.back_target(&c, Some(A), &session).as_deref(),
            Some(MAIN_ID)
        );
        // Principal também no QR code: a extra logada.
        session.offline.insert(MAIN_ID.into());
        assert_eq!(
            accounts.back_target(&c, Some(A), &session).as_deref(),
            Some(B)
        );
        assert_eq!(
            accounts.back_target(MAIN_ID, Some(A), &session).as_deref(),
            Some(B)
        );
        // Todas no QR code: a conta nova ainda tem saída (a principal); a
        // principal não tem para onde ir.
        session.offline.insert(B.into());
        assert_eq!(
            accounts.back_target(&c, None, &session).as_deref(),
            Some(MAIN_ID)
        );
        assert_eq!(accounts.back_target(MAIN_ID, None, &session), None);
        assert_eq!(
            accounts.back_target(A, None, &session).as_deref(),
            Some(MAIN_ID)
        );
    }

    const J1: &str = "https://pps.whatsapp.net/v/t61.24694-24/111_n.jpg?ccb=11-4&oh=01_A&oe=68";
    const J2: &str = "https://pps.whatsapp.net/v/t61.24694-24/111_n.jpg?ccb=11-4&oh=01_B&oe=69";
    const OTHER: &str = "https://pps.whatsapp.net/v/t61.24694-24/999_n.jpg?oh=x&oe=y";

    fn live(pairs: &[(&str, &str)]) -> Session {
        Session {
            live: pairs
                .iter()
                .map(|(id, url)| (id.to_string(), photo_key(url).unwrap()))
                .collect(),
            ..Session::default()
        }
    }

    #[test]
    fn chave_da_foto_ignora_a_assinatura() {
        assert_eq!(photo_key(J1), photo_key(J2));
        assert_ne!(photo_key(J1), photo_key(OTHER));
        assert_eq!(
            photo_key(J1).as_deref(),
            Some("pps.whatsapp.net/v/t61.24694-24/111_n.jpg")
        );
        for bad in [
            "",
            "https://evil.example/v/t61.24694-24/111_n.jpg",
            "data:x",
        ] {
            assert_eq!(photo_key(bad), None);
        }
    }

    #[test]
    fn mesmo_whatsapp_em_duas_contas() {
        let with = |id: &str, photo: &str| Account {
            photo: photo.into(),
            ..extra(id)
        };
        let accounts = Accounts {
            list: vec![with(MAIN_ID, J1), with(A, J2), with(B, OTHER)],
            ..Accounts::default()
        }
        .sanitized();
        let session = live(&[(MAIN_ID, J1), (A, J2), (B, OTHER)]);
        // A cópia é a que entrou depois; a principal sempre fica.
        assert_eq!(
            accounts.duplicates(&session),
            [(A.to_string(), MAIN_ID.to_string())]
        );
        let page = accounts.for_page(MAIN_ID, &HashMap::new(), None, &session);
        assert_eq!(page["list"][1]["same"], true);
        assert_eq!(page["list"][2]["same"], false);
        let page = accounts.for_page(A, &HashMap::new(), None, &session);
        assert_eq!(page["list"][0]["same"], true);
        assert_eq!(
            page["list"][1]["same"], false,
            "a própria conta não é cópia"
        );
        let page = accounts.for_page(B, &HashMap::new(), None, &session);
        assert_eq!(page["list"][0]["same"], false);
        assert_eq!(page["list"][1]["same"], false);
        // Três contas no mesmo número: cada uma vê as outras duas como cópia.
        let session = live(&[(MAIN_ID, J1), (A, J2), (B, J1)]);
        let page = accounts.for_page(A, &HashMap::new(), None, &session);
        assert_eq!(page["list"][0]["same"], true);
        assert_eq!(page["list"][2]["same"], true);
        assert_eq!(accounts.duplicates(&session).len(), 2);
    }

    #[test]
    fn foto_velha_nao_faz_copia_nem_aparece() {
        // A principal caiu no QR code com a foto antiga gravada; a extra está
        // logada no mesmo número. A gravada não conta: nada de cópia, e a
        // principal vai para a barra sem foto.
        let with = |id: &str, photo: &str| Account {
            photo: photo.into(),
            ..extra(id)
        };
        let accounts = Accounts {
            list: vec![with(MAIN_ID, J1), with(A, J2)],
            ..Accounts::default()
        }
        .sanitized();
        let mut session = live(&[(A, J2)]);
        assert!(accounts.duplicates(&session).is_empty());
        session.offline.insert(MAIN_ID.into());
        let page = accounts.for_page(A, &HashMap::new(), None, &session);
        assert_eq!(page["list"][0]["photo"], "");
        assert_eq!(page["list"][0]["offline"], true);
        assert_eq!(page["list"][0]["same"], false);
        assert_eq!(page["list"][1]["photo"], J2);
        // Mesmo que a página da principal tenha informado a foto antes de
        // cair: no QR code ela não vale.
        session.live.insert(MAIN_ID.into(), photo_key(J1).unwrap());
        assert!(accounts.duplicates(&session).is_empty());
        // Contas sem foto nunca são dadas como cópia.
        let blank = Accounts {
            list: vec![extra(MAIN_ID), extra(A)],
            ..Accounts::default()
        };
        assert!(blank.duplicates(&Session::default()).is_empty());
    }

    #[test]
    fn estado_da_sessao_e_nao_lidas_sem_copia() {
        let state = State::load(None);
        state.update(|a| {
            a.list.push(extra(A));
            a.list.push(extra(B));
        });
        assert!(state.set_live(MAIN_ID, photo_key(J1).unwrap()));
        assert!(
            !state.set_live(MAIN_ID, photo_key(J2).unwrap()),
            "mesma foto"
        );
        assert!(state.set_live(A, photo_key(J2).unwrap()));
        state.set_unread(MAIN_ID, 68);
        state.set_unread(A, 68);
        state.set_unread(B, 2);
        // O mesmo WhatsApp em duas contas conta uma vez só.
        assert_eq!(state.total_unread(), 70);
        // A principal cai no QR code: a foto dela some e a extra deixa de
        // ser cópia (é a única sessão logada daquele número).
        assert!(state.set_offline(MAIN_ID));
        assert!(!state.set_offline(MAIN_ID));
        assert!(!state.session().live.contains_key(MAIN_ID));
        assert_eq!(state.total_unread(), 138);
        assert!(state.set_online(MAIN_ID));
        assert!(!state.set_online(MAIN_ID));
        assert!(state.set_live(MAIN_ID, photo_key(J1).unwrap()));
        assert_eq!(state.total_unread(), 70);
    }

    #[test]
    fn marca_de_vinculada_fica_sem_a_foto() {
        // Conta vinculada que caiu no QR code perde a foto, mas não volta a
        // parecer nunca vinculada: o "Voltar" não a apaga.
        let accounts = Accounts {
            list: vec![
                extra(MAIN_ID),
                Account {
                    photo: J1.into(),
                    ..fresh(A)
                },
            ],
            ..Accounts::default()
        }
        .sanitized();
        assert!(accounts.list[1].linked && !accounts.list[1].fresh);
        let mut cleared = accounts.clone();
        cleared.list[1].photo.clear();
        let text = serde_json::to_string(&cleared).unwrap();
        let back: Accounts = serde_json::from_str::<Accounts>(&text).unwrap().sanitized();
        assert!(back.list[1].linked);
        assert!(!back.can_discard(A));
        // Conta de antes da 1.3.2 sem foto e sem marca nenhuma: sem como
        // saber se foi vinculada, então também não é apagada sem perguntar.
        let old =
            format!(r#"{{"list":[{{"id":"main"}},{{"id":"{A}","photo":"","fresh":false}}]}}"#);
        let old: Accounts = serde_json::from_str::<Accounts>(&old).unwrap().sanitized();
        assert!(!old.list[1].linked);
        assert!(!old.can_discard(A));
    }

    #[test]
    fn arquivo_antigo_sem_marca_de_conta_nova() {
        let old =
            format!(r#"{{"list":[{{"id":"main"}},{{"id":"{A}","photo":""}}],"active":"{A}"}}"#);
        let accounts: Accounts = serde_json::from_str(&old).unwrap();
        let accounts = accounts.sanitized();
        assert!(
            !accounts.can_discard(A),
            "conta da 1.3.0 nunca é apagada pelo Voltar"
        );
        let text = serde_json::to_string(&Accounts {
            list: vec![extra(MAIN_ID), fresh(A)],
            ..Accounts::default()
        })
        .unwrap();
        let back: Accounts = serde_json::from_str(&text).unwrap();
        assert!(back.can_discard(A));
    }

    #[test]
    fn grava_e_le_de_volta() {
        let dir = std::env::temp_dir().join(format!("wl-accounts-{}", std::process::id()));
        let path = dir.join("accounts.json");
        let state = State::load(Some(path.clone()));
        state.update(|a| {
            a.list.push(extra(A));
            a.active = A.into();
        });
        let again = State::load(Some(path.clone())).get();
        assert_eq!(again.list.len(), 2);
        assert_eq!(again.active, A);

        fs::write(&path, "{quebrado").unwrap();
        assert_eq!(State::load(Some(path.clone())).get(), Accounts::default());
        assert!(path.with_extension("json.bad").exists());
        let _ = fs::remove_dir_all(dir);
    }

    fn three() -> Accounts {
        Accounts {
            list: vec![extra(MAIN_ID), extra(A), extra(B)],
            active: A.into(),
            ..Accounts::default()
        }
        .sanitized()
    }

    const T0: u64 = 1_766_400_000;

    #[test]
    fn remover_vai_para_a_lixeira_e_desfazer_devolve_igual() {
        let before = three();
        let mut a = before.clone();
        assert_eq!(a.remove_account(A, T0), Some(Removal::Trashed));
        let a = a.sanitized();
        assert_eq!(
            a.list.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
            [MAIN_ID, B]
        );
        assert_eq!(a.active, MAIN_ID, "a da frente saiu: a principal entra");
        // O perfil (a sessão) não vai para a fila de apagar.
        assert!(a.pending_removal.is_empty());
        assert_eq!(a.trash.len(), 1);
        assert_eq!((a.trash[0].position, a.trash[0].active), (1, true));
        let mut a = a;
        let removed = a.restore(A).unwrap();
        assert!(removed.active, "volta para a frente");
        let mut a = a.sanitized();
        assert_eq!(a.list, before.list, "mesma posição, foto e marcas");
        assert!(a.trash.is_empty());
        assert!(a.restore(A).is_none(), "uso único");
        // Nunca a principal, nem conta fora da lista.
        let mut b = three();
        assert!(b.remove_account(MAIN_ID, T0).is_none());
        assert!(b.remove_account(&"c".repeat(32), T0).is_none());
        assert_eq!(b, three());
    }

    #[test]
    fn confirmacao_forjada_de_remocao_e_recuperavel() {
        // O pop-up vive no mesmo mundo JavaScript do WhatsApp Web: um script
        // da página consegue confirmar "Remover" de outra conta (o host não
        // distingue clique de script). O efeito é reversível: a conta vai
        // para a lixeira, a sessão fica, e "Desfazer"/"Restaurar" devolve
        // tudo como estava.
        use crate::ask::{Answered, Questions};
        let before = three();
        let mut q: Questions<()> = Questions::default();
        q.page_ready("main", 0);
        q.ask("forjada", "main", removal_question(3, false), (), 0);
        q.shown("main", "forjada", 10);
        let choice = match q.answer(
            "main",
            "forjada",
            "remove",
            false,
            10 + crate::ask::MIN_DANGER_MS,
        ) {
            Answered::Done(r, _) => r.choice,
            other => panic!("{other:?}"),
        };
        assert_eq!(choice, "remove", "o host aceita: nada prova o clique");
        let mut a = before.clone();
        assert_eq!(a.remove_account(B, T0), Some(Removal::Trashed));
        let a = a.sanitized();
        assert!(!a.contains(B));
        assert!(
            a.pending_removal.is_empty(),
            "a sessão da Conta 3 não foi apagada"
        );
        let page = a.for_page(MAIN_ID, &HashMap::new(), None, &Session::default());
        assert_eq!(page["trash"][0]["id"], B);
        assert_eq!(page["trash"][0]["until"], (T0 + TRASH_SECS) * 1000);
        let mut a = a;
        a.restore(B).unwrap();
        assert_eq!(a.sanitized().list, before.list);
    }

    #[test]
    fn lixeira_vence_em_sete_dias_e_ao_abrir_o_app() {
        let mut a = three();
        a.remove_account(B, T0);
        let mut a = a.sanitized();
        assert!(!a.purge_trash(T0 + TRASH_SECS - 1));
        assert_eq!(a.trash.len(), 1);
        // Gravada em disco e lida de novo no próximo início, já vencida.
        let text = serde_json::to_string(&a).unwrap();
        let mut again = serde_json::from_str::<Accounts>(&text).unwrap().sanitized();
        assert_eq!(again.trash, a.trash);
        assert!(again.purge_trash(T0 + TRASH_SECS));
        assert!(again.trash.is_empty());
        assert_eq!(again.pending_removal, [B], "só agora o perfil é apagado");
        assert!(again.restore(B).is_none());
        // Relógio que voltou: conta a partir de agora, não some na hora
        // nem fica para sempre.
        let mut c = three();
        c.remove_account(A, T0 + 1_000_000);
        assert!(!c.purge_trash(T0));
        assert_eq!(c.trash[0].removed_at, T0);
        assert!(c.purge_trash(T0 + TRASH_SECS));
    }

    #[test]
    fn lixeira_corrigida_e_sem_teto() {
        let mut a = three();
        a.trash = vec![
            Removed {
                account: extra("x"),
                ..Removed::default()
            },
            Removed {
                account: extra(A),
                ..Removed::default()
            },
            Removed {
                account: extra(&"c".repeat(32)),
                position: 0,
                ..Removed::default()
            },
            Removed {
                account: extra(&"c".repeat(32)),
                ..Removed::default()
            },
        ];
        a.trash[2].account.photo = "javascript:alert(1)".into();
        let a = a.sanitized();
        assert_eq!(
            a.trash.len(),
            1,
            "id inválido, conta na lista e repetida saem"
        );
        assert_eq!(a.trash[0].account.id, "c".repeat(32));
        assert_eq!(a.trash[0].position, 1);
        assert!(a.trash[0].account.photo.is_empty());
        // Sem teto por quantidade: nenhuma conta sai da lixeira por causa
        // de outra; só o prazo tira.
        let mut b = Accounts::default();
        let ids: Vec<String> = (0..40).map(|i| format!("{i:032x}")).collect();
        for id in &ids {
            b.list.push(extra(id));
        }
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(b.remove_account(id, T0 + i as u64), Some(Removal::Trashed));
        }
        assert_eq!(b.trash.len(), ids.len());
        assert!(b.pending_removal.is_empty());
        // Restaurar com a lista menor vai para o fim.
        let last = ids[ids.len() - 1].clone();
        b.trash.iter_mut().for_each(|r| r.position = 99);
        b.restore(&last).unwrap();
        assert_eq!(b.list.last().unwrap().id, last);
    }

    #[test]
    fn pergunta_de_remover_fala_da_lixeira_e_tem_prazo_escondida() {
        let q = removal_question(2, false);
        assert!(q.text.contains("7 dias") && q.text.contains("desfazer"));
        assert!(!q.text.contains("é apagada;"), "não diz que apaga na hora");
        // Conta nunca vinculada sai de vez: o texto não promete desfazer.
        let q = removal_question(2, true);
        assert!(q.text.contains("ainda não foi conectada"));
        assert!(!q.text.contains("desfazer") && !q.text.contains("dias"));
        assert_eq!(q.buttons, removal_question(2, false).buttons);
        for q in [
            removal_question(2, false),
            removal_question(2, true),
            duplicate_question(2, 1),
            isolation_notice(),
        ] {
            assert_eq!(q.hidden_ttl_ms, Some(ACCOUNT_QUESTION_HIDDEN_MS));
        }
    }

    #[test]
    fn perguntas_de_conta_tem_saida_segura_e_botao_de_perigo_claro() {
        for q in [
            removal_question(2, false),
            removal_question(2, true),
            duplicate_question(2, 1),
        ] {
            assert_eq!(q.safe, "keep");
            assert_eq!(q.focus, "keep", "o foco inicial é o botão seguro");
            let remove = q.buttons.iter().find(|b| b.id == "remove").unwrap();
            assert_eq!(remove.label, "Remover Conta 2");
            assert_eq!(remove.style, STYLE_DANGER);
            let keep = q.buttons.iter().find(|b| b.id == "keep").unwrap();
            assert_eq!(keep.style, "");
            assert!(q.check.is_none() && q.ttl_ms.is_none());
            // Nunca Sim/Não genérico.
            assert!(q
                .buttons
                .iter()
                .all(|b| !["Sim", "Não", "Yes", "No", "OK"].contains(&b.label.as_str())));
        }
        assert_eq!(duplicate_question(3, 1).buttons[0].label, "Manter as duas");
        assert!(duplicate_question(3, 1)
            .title
            .contains("Conta 3 é o mesmo WhatsApp da Conta 1"));
        let notice = isolation_notice();
        assert_eq!(notice.buttons.len(), 1);
        assert_eq!((notice.safe.as_str(), notice.focus.as_str()), ("ok", "ok"));
        assert_eq!(notice.buttons[0].label, "Entendi");
    }

    #[test]
    fn conta_nunca_vinculada_removida_sai_de_vez_sem_lixeira() {
        let mut a = Accounts {
            list: vec![extra(MAIN_ID), extra(A), fresh(B)],
            active: B.into(),
            ..Accounts::default()
        }
        .sanitized();
        assert_eq!(a.remove_account(B, T0), Some(Removal::Discarded));
        let mut a = a.sanitized();
        assert!(a.trash.is_empty(), "não ocupa lugar na lixeira");
        assert_eq!(a.pending_removal, [B], "perfil apagado na hora");
        assert_eq!(a.active, MAIN_ID);
        assert!(a.restore(B).is_none());
        // Vinculada entre a pergunta e a resposta: vai para a lixeira.
        let mut b = Accounts {
            list: vec![extra(MAIN_ID), fresh(B)],
            ..Accounts::default()
        }
        .sanitized();
        b.list[1].linked = true;
        let mut b = b.sanitized();
        assert_eq!(b.remove_account(B, T0), Some(Removal::Trashed));
        assert!(b.pending_removal.is_empty());
        // Conta de antes da 1.3.2, sem marca nenhuma: lixeira.
        let mut c = Accounts {
            list: vec![
                extra(MAIN_ID),
                Account {
                    id: A.into(),
                    ..Account::default()
                },
            ],
            ..Accounts::default()
        }
        .sanitized();
        assert_eq!(c.remove_account(A, T0), Some(Removal::Trashed));
    }

    #[test]
    fn contas_novas_removidas_nao_empurram_a_vitima_para_fora_da_lixeira() {
        // Revisão 3: um script remove a Conta 2 por confirmação forjada e,
        // em seguida, cria e remove contas novas sem parar ("addAccount" +
        // "removeAccount" forjado), inclusive dando-as como vinculadas
        // ("accountLinked" também vem da página). A Conta 2 continua na
        // lixeira, restaurável, e o perfil dela não vai para a fila de apagar.
        let state = State::load(None);
        state.update(|a| {
            a.list.push(Account {
                linked: true,
                ..extra(A)
            });
            a.list.push(extra(B));
        });
        let before = state.get();
        state.update(|a| assert_eq!(a.remove_account(A, T0), Some(Removal::Trashed)));
        for i in 0..60u64 {
            let id = format!("{:032x}", 0xabc000 + i);
            // Como `add`: conta nova, nunca vinculada, no fim da lista.
            state.update(|a| {
                a.list.push(fresh(&id));
                a.active = id.clone();
            });
            if i % 2 == 1 {
                // Como `mark_linked`, que a página pode pedir.
                state.update(|a| {
                    let account = a.list.iter_mut().find(|x| x.id == id).unwrap();
                    account.linked = true;
                    account.fresh = false;
                });
            }
            let mut removal = None;
            state.update(|a| removal = a.remove_account(&id, T0 + 10 + i));
            let expected = if i % 2 == 1 {
                Removal::Trashed
            } else {
                Removal::Discarded
            };
            assert_eq!(removal, Some(expected));
        }
        let after = state.get();
        assert_eq!(
            after.trash.len(),
            31,
            "a vítima e as 30 dadas como vinculadas"
        );
        assert!(after.trash.iter().any(|r| r.account.id == A));
        assert!(!after.pending_removal.contains(&A.to_string()));
        assert_eq!(after.pending_removal.len(), 30, "só as nunca vinculadas");
        // A página mostra a vítima nas Configurações, mesmo depois das outras.
        let page = after.for_page(MAIN_ID, &HashMap::new(), None, &Session::default());
        let listed: Vec<&str> = page["trash"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert_eq!(listed.len(), 31);
        assert_eq!(listed.last(), Some(&A));
        // Antes do prazo nada vence; restaurar devolve a lista de antes.
        let mut a = after;
        assert!(!a.purge_trash(T0 + TRASH_SECS - 1));
        assert!(a.restore(A).is_some(), "a vítima continua restaurável");
        let a = a.sanitized();
        assert_eq!(
            a.list.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
            before
                .list
                .iter()
                .map(|x| x.id.as_str())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn nao_lidas_somam_todas_as_contas() {
        let state = State::load(None);
        assert!(state.set_unread(MAIN_ID, 3));
        assert!(!state.set_unread(MAIN_ID, 3));
        assert!(state.set_unread(A, u32::MAX));
        assert_eq!(state.total_unread(), u32::MAX);
        state.forget_unread(A);
        assert_eq!(state.total_unread(), 3);
    }
}
