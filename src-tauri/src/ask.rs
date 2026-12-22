//! Perguntas do host mostradas como pop-up dentro da página (máquina de
//! estados pura, sem Tauri nem Windows; testada no Linux também).
//!
//! O host decide o que perguntar, a quem (a janela de uma conta) e o que fazer
//! com a resposta. A página só desenha o pop-up e devolve a escolha para o id
//! que o host gerou. Uma resposta só vale uma vez, só da janela a quem a
//! pergunta foi feita e só com uma das escolhas oferecidas. Qualquer outro
//! caminho de saída (Esc, fechar, janela fechada, app bloqueado, tempo
//! esgotado) vale a escolha segura.
//!
//! Cada janela tem uma fila: a página mostra uma pergunta por vez, e a
//! próxima só é enviada depois que a anterior foi respondida. Se a página
//! recarregar, a pergunta da frente é enviada de novo quando ela avisar que
//! está pronta. Se a página não confirmar que mostrou a pergunta a tempo
//! (página travada, sem o script), ela sai da página (`askClose`) e vai para
//! uma caixa do próprio Windows (`tick` devolve a lista), que responde por
//! `answer_native`; uma confirmação atrasada da página é ignorada.
//!
//! O pop-up vive no mesmo mundo JavaScript do WhatsApp Web: qualquer script
//! da página consegue ler a pergunta e responder por ela. O id aleatório só
//! garante que a resposta é para esta pergunta, não que foi uma pessoa quem
//! clicou, e nada aqui tenta provar isso. A proteção fica no efeito de cada
//! escolha: remover uma conta é reversível (lixeira com "Desfazer", veja
//! `accounts`), "Abrir" só existe para tipos de arquivo da lista branca e
//! nunca fica lembrado (`Button::remember`), e "Não perguntar de novo" só
//! lembra escolhas que não abrem nada. O botão de perigo ainda espera
//! `MIN_DANGER_MS` com o pop-up na tela (clique duplo que cai nele não
//! vale), e quem age confere o estado de novo antes de agir.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::Serialize;
use serde_json::{json, Value};

/// Tempo para a página confirmar que mostrou a pergunta.
pub const ACK_MS: u64 = 4_000;
/// O mesmo, nos primeiros `FRESH_MS` depois de a página ficar pronta (a
/// sincronização inicial do WhatsApp Web pesa na thread da página).
pub const ACK_FRESH_MS: u64 = 12_000;
pub const FRESH_MS: u64 = 30_000;
/// Tempo para uma página que recarregou (ou ainda não abriu) ficar pronta.
pub const RELOAD_GRACE_MS: u64 = 15_000;
/// Uma escolha perigosa só vale com o pop-up na tela há pelo menos isto.
pub const MIN_DANGER_MS: u64 = 400;

pub const STYLE_DANGER: &str = "danger";
pub const STYLE_PRIMARY: &str = "primary";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Button {
    pub id: String,
    pub label: String,
    /// "", "primary" ou "danger".
    pub style: &'static str,
    /// Linha de explicação embaixo do rótulo (opcional).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hint: String,
    /// Pode ficar lembrada com "Não perguntar de novo". Só escolhas que não
    /// abrem nada (salvar); "Abrir" nunca é lembrado.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub remember: bool,
}

impl Button {
    pub fn new(id: &str, label: impl Into<String>, style: &'static str) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            style,
            hint: String::new(),
            remember: false,
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    /// Escolha que pode ficar lembrada ("Não perguntar de novo").
    pub fn rememberable(mut self) -> Self {
        self.remember = true;
        self
    }
}

/// Arquivo de um download (só para mostrar).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct FileInfo {
    pub name: String,
    /// Já formatado ("2,4 MB"); vazio se desconhecido.
    pub size: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Question {
    /// "download", "warning" ou "info": o ícone do pop-up.
    pub kind: &'static str,
    pub title: String,
    /// Parágrafos separados por linha em branco.
    pub text: String,
    pub buttons: Vec<Button>,
    /// Escolha de Esc, do X e de qualquer cancelamento. Vale mesmo sem botão.
    pub safe: String,
    /// Botão com o foco inicial (Enter).
    pub focus: String,
    /// Texto da caixa "Não perguntar de novo"; `None` = sem caixa.
    pub check: Option<String>,
    pub file: Option<FileInfo>,
    /// Some(ms): passa a valer a escolha segura depois disso.
    pub ttl_ms: Option<u64>,
    /// Some(ms): com a janela da pergunta escondida (troca de conta) por
    /// este tempo, vale a escolha segura. `None`: espera a janela voltar
    /// (downloads).
    pub hidden_ttl_ms: Option<u64>,
}

impl Question {
    pub fn allows(&self, choice: &str) -> bool {
        choice == self.safe || self.buttons.iter().any(|b| b.id == choice)
    }

    pub fn is_danger(&self, choice: &str) -> bool {
        self.buttons
            .iter()
            .any(|b| b.id == choice && b.style == STYLE_DANGER)
    }

    /// "Não perguntar de novo" vale para esta escolha: a caixa existe e o
    /// botão pode ser lembrado. A escolha segura (cancelar) nunca é.
    pub fn can_remember(&self, choice: &str) -> bool {
        self.check.is_some() && self.buttons.iter().any(|b| b.id == choice && b.remember)
    }

    /// Mensagem para a página.
    pub fn message(&self, id: &str) -> Value {
        json!({
            "wl": "ask",
            "id": id,
            "kind": self.kind,
            "title": self.title,
            "text": self.text,
            "buttons": self.buttons,
            "safe": self.safe,
            "focus": self.focus,
            "check": self.check,
            "file": self.file,
        })
    }
}

/// Mensagem a enviar à página de uma janela.
#[derive(Clone, Debug, PartialEq)]
pub struct Post {
    pub label: String,
    pub message: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// Respondida no pop-up da página.
    Page,
    /// Respondida na caixa do Windows.
    Native,
    /// Janela fechada, app bloqueado ou desistência do host.
    Cancelled,
    Expired,
    /// Resolvida pelo host com uma escolha já lembrada ("Não perguntar de
    /// novo" marcado em outra pergunta do mesmo tipo).
    Settled,
}

#[derive(Debug)]
pub struct Resolved<T> {
    pub id: String,
    pub label: String,
    pub choice: String,
    pub remember: bool,
    pub cause: Cause,
    pub payload: T,
}

/// Resultado de uma resposta vinda da página.
#[derive(Debug)]
pub enum Answered<T> {
    Done(Resolved<T>, Vec<Post>),
    /// Escolha perigosa rápida demais: a pergunta volta para a página.
    Again(Vec<Post>),
    /// Id desconhecido ou já usado, janela errada, escolha fora da lista.
    Refused,
}

/// Pergunta que saiu da página e vai para a caixa do Windows.
#[derive(Clone, Debug, PartialEq)]
pub struct Native {
    pub id: String,
    pub label: String,
    pub question: Question,
}

/// Resultado da confirmação `askShown`.
#[derive(Debug, PartialEq)]
pub enum Shown {
    Yes,
    /// Id desconhecido ou já resolvido, outra janela, ou pergunta que já foi
    /// para a caixa do Windows (confirmação atrasada): o pop-up que a página
    /// mostrou não vale e deve ser fechado (`askClose`).
    No,
}

#[derive(Debug)]
pub struct Tick<T> {
    pub resolved: Vec<Resolved<T>>,
    pub native: Vec<Native>,
    pub posts: Vec<Post>,
}

struct Pending<T> {
    label: String,
    question: Question,
    payload: T,
    created: u64,
    /// Enviada à página atual (zera quando ela recarrega).
    posted: bool,
    shown_at: Option<u64>,
    /// Sem confirmação até aqui, vai para a caixa do Windows.
    deadline: u64,
    native: bool,
    /// Desde quando a janela da pergunta está escondida (troca de conta).
    hidden_since: Option<u64>,
}

pub struct Questions<T> {
    pending: HashMap<String, Pending<T>>,
    /// Ordem por janela; só a primeira está na página.
    queue: HashMap<String, VecDeque<String>>,
    /// Janelas cuja página avisou "pronta" desde a última navegação.
    ready: HashSet<String>,
    /// Quando cada página ficou pronta (confirmação com mais folga no começo).
    ready_at: HashMap<String, u64>,
}

impl<T> Default for Questions<T> {
    fn default() -> Self {
        Self {
            pending: HashMap::new(),
            queue: HashMap::new(),
            ready: HashSet::new(),
            ready_at: HashMap::new(),
        }
    }
}

impl<T> Questions<T> {
    pub fn is_ready(&self, label: &str) -> bool {
        self.ready.contains(label)
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    #[cfg(test)]
    pub fn contains(&self, id: &str) -> bool {
        self.pending.contains_key(id)
    }

    /// A pergunta está pendente e é da caixa do Windows (não voltou para a
    /// página).
    pub fn is_native(&self, id: &str) -> bool {
        self.pending.get(id).is_some_and(|p| p.native)
    }

    /// Prazo para a página da janela confirmar uma pergunta enviada agora.
    fn ack_wait(&self, label: &str, now: u64) -> u64 {
        match self.ready_at.get(label) {
            Some(at) if now.saturating_sub(*at) < FRESH_MS => ACK_FRESH_MS,
            _ => ACK_MS,
        }
    }

    /// Janela da pergunta pendente e se ela está na caixa do Windows.
    #[cfg(test)]
    pub fn place(&self, id: &str) -> Option<(&str, bool)> {
        self.pending.get(id).map(|p| (p.label.as_str(), p.native))
    }

    /// Ids de uma janela, na ordem da fila.
    #[cfg(test)]
    pub fn queued(&self, label: &str) -> Vec<String> {
        self.queue
            .get(label)
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Põe a pergunta na fila da janela. `id` vem do host (aleatório).
    pub fn ask(
        &mut self,
        id: &str,
        label: &str,
        question: Question,
        payload: T,
        now: u64,
    ) -> Vec<Post> {
        if self.pending.contains_key(id) {
            return Vec::new();
        }
        let wait = if self.is_ready(label) {
            self.ack_wait(label, now)
        } else {
            RELOAD_GRACE_MS
        };
        self.pending.insert(
            id.to_string(),
            Pending {
                label: label.to_string(),
                question,
                payload,
                created: now,
                posted: false,
                shown_at: None,
                deadline: now + wait,
                native: false,
                hidden_since: None,
            },
        );
        self.queue
            .entry(label.to_string())
            .or_default()
            .push_back(id.to_string());
        self.post_head(label, now).into_iter().collect()
    }

    /// Pergunta que vai direto para a caixa do Windows (nenhuma página pronta).
    pub fn ask_native(
        &mut self,
        id: &str,
        label: &str,
        question: Question,
        payload: T,
        now: u64,
    ) -> Native {
        let native = Native {
            id: id.to_string(),
            label: label.to_string(),
            question: question.clone(),
        };
        self.pending.insert(
            id.to_string(),
            Pending {
                label: label.to_string(),
                question,
                payload,
                created: now,
                posted: false,
                shown_at: None,
                deadline: now,
                native: true,
                hidden_since: None,
            },
        );
        native
    }

    /// Envia a primeira da fila, se a página estiver pronta e ainda não a tiver.
    fn post_head(&mut self, label: &str, now: u64) -> Option<Post> {
        if !self.ready.contains(label) {
            return None;
        }
        let id = self.queue.get(label)?.front()?.clone();
        let wait = self.ack_wait(label, now);
        let p = self.pending.get_mut(&id)?;
        if p.posted {
            return None;
        }
        p.posted = true;
        p.shown_at = None;
        p.deadline = now + wait;
        Some(Post {
            label: label.to_string(),
            message: p.question.message(&id),
        })
    }

    /// A página confirmou que a pergunta está na tela. Confirmação de
    /// pergunta que já foi para a caixa do Windows chega tarde demais: a
    /// caixa continua sendo a única resposta (e a página já recebeu
    /// `askClose`).
    pub fn shown(&mut self, label: &str, id: &str, now: u64) -> Shown {
        match self.pending.get_mut(id) {
            Some(p) if p.label == label && p.posted && !p.native => {
                p.shown_at.get_or_insert(now);
                Shown::Yes
            }
            _ => Shown::No,
        }
    }

    /// Resposta vinda da página da janela `label`.
    pub fn answer(
        &mut self,
        label: &str,
        id: &str,
        choice: &str,
        remember: bool,
        now: u64,
    ) -> Answered<T> {
        let Some(p) = self.pending.get_mut(id) else {
            return Answered::Refused;
        };
        if p.label != label || p.native || !p.posted || !p.question.allows(choice) {
            return Answered::Refused;
        }
        let too_soon = p.question.is_danger(choice)
            && !p
                .shown_at
                .is_some_and(|at| now.saturating_sub(at) >= MIN_DANGER_MS);
        if too_soon {
            p.posted = false;
            return Answered::Again(self.post_head(label, now).into_iter().collect());
        }
        let remember = remember && p.question.can_remember(choice);
        let (resolved, posts) = self.finish(id, choice.to_string(), remember, Cause::Page, now);
        match resolved {
            Some(r) => Answered::Done(r, posts),
            None => Answered::Refused,
        }
    }

    /// Resposta da caixa do Windows. Botão desconhecido = escolha segura.
    pub fn answer_native(
        &mut self,
        id: &str,
        choice: &str,
        checked: bool,
        now: u64,
    ) -> Option<(Resolved<T>, Vec<Post>)> {
        let p = self.pending.get(id)?;
        if !p.native {
            return None;
        }
        let choice = if p.question.allows(choice) {
            choice.to_string()
        } else {
            p.question.safe.clone()
        };
        let remember = checked && p.question.can_remember(&choice);
        let (resolved, posts) = self.finish(id, choice, remember, Cause::Native, now);
        resolved.map(|r| (r, posts))
    }

    /// O host desiste da pergunta (vale a escolha segura).
    pub fn cancel(&mut self, id: &str, now: u64) -> Option<(Resolved<T>, Vec<Post>)> {
        let safe = self.pending.get(id)?.question.safe.clone();
        let (resolved, posts) = self.finish(id, safe, false, Cause::Cancelled, now);
        resolved.map(|r| (r, posts))
    }

    /// Tira a pergunta; fecha o pop-up se estava na página e manda a próxima.
    fn finish(
        &mut self,
        id: &str,
        choice: String,
        remember: bool,
        cause: Cause,
        now: u64,
    ) -> (Option<Resolved<T>>, Vec<Post>) {
        let Some(p) = self.pending.remove(id) else {
            return (None, Vec::new());
        };
        let mut posts = Vec::new();
        if let Some(q) = self.queue.get_mut(&p.label) {
            q.retain(|other| other != id);
            if q.is_empty() {
                self.queue.remove(&p.label);
            }
        }
        if p.posted && cause != Cause::Page && self.ready.contains(&p.label) {
            posts.push(Post {
                label: p.label.clone(),
                message: json!({ "wl": "askClose", "id": id }),
            });
        }
        posts.extend(self.post_head(&p.label, now));
        let resolved = Resolved {
            id: id.to_string(),
            label: p.label,
            choice,
            remember,
            cause,
            payload: p.payload,
        };
        (Some(resolved), posts)
    }

    /// A página da janela avisou que está pronta: recebe a pergunta da frente.
    pub fn page_ready(&mut self, label: &str, now: u64) -> Vec<Post> {
        if self.ready.insert(label.to_string()) {
            self.ready_at.insert(label.to_string(), now);
        }
        self.post_head(label, now).into_iter().collect()
    }

    /// Um documento novo começou a carregar na janela (recarga ou navegação
    /// de verdade): o pop-up some com a página antiga. Navegação cancelada ou
    /// que vira download não chega aqui (veja bridge.rs).
    pub fn page_gone(&mut self, label: &str, now: u64) {
        self.ready.remove(label);
        self.ready_at.remove(label);
        let head = self.queue.get(label).and_then(|q| q.front()).cloned();
        for (id, p) in self.pending.iter_mut() {
            if p.label != label {
                continue;
            }
            // Na caixa do Windows: a página nova não a recebe de volta.
            if p.native {
                p.posted = false;
            } else if head.as_deref() == Some(id.as_str()) {
                p.posted = false;
                p.shown_at = None;
                p.deadline = now + RELOAD_GRACE_MS;
            }
        }
    }

    /// A janela foi escondida (outra conta entrou na frente): as perguntas
    /// dela com `hidden_ttl_ms` passam a contar o prazo (a caixa do Windows
    /// não conta: ela fica na tela).
    pub fn window_hidden(&mut self, label: &str, now: u64) {
        for p in self.pending.values_mut() {
            if p.label == label && !p.native && p.question.hidden_ttl_ms.is_some() {
                p.hidden_since.get_or_insert(now);
            }
        }
    }

    /// A janela voltou para a frente: o prazo de escondida para.
    pub fn window_shown(&mut self, label: &str) {
        for p in self.pending.values_mut() {
            if p.label == label {
                p.hidden_since = None;
            }
        }
    }

    /// O host resolve de uma vez as perguntas pendentes para as quais `pick`
    /// devolve uma escolha (que precisa estar entre as oferecidas), em todas
    /// as janelas: pop-ups na página fecham e as filas andam.
    pub fn settle(
        &mut self,
        pick: impl Fn(&Question) -> Option<String>,
        now: u64,
    ) -> (Vec<Resolved<T>>, Vec<Post>) {
        let chosen: Vec<(String, String)> = self
            .pending
            .iter()
            .filter_map(|(id, p)| {
                let choice = pick(&p.question).filter(|c| p.question.allows(c))?;
                Some((id.clone(), choice))
            })
            .collect();
        let mut resolved = Vec::new();
        let mut posts = Vec::new();
        let mut labels = HashSet::new();
        // Tudo sai das filas antes de alguma pergunta seguinte ser enviada.
        for (id, choice) in chosen {
            let Some(p) = self.pending.remove(&id) else {
                continue;
            };
            if let Some(q) = self.queue.get_mut(&p.label) {
                q.retain(|other| other != &id);
                if q.is_empty() {
                    self.queue.remove(&p.label);
                }
            }
            if p.posted && self.ready.contains(&p.label) {
                posts.push(Post {
                    label: p.label.clone(),
                    message: json!({ "wl": "askClose", "id": id }),
                });
            }
            labels.insert(p.label.clone());
            resolved.push(Resolved {
                id,
                label: p.label,
                choice,
                remember: false,
                cause: Cause::Settled,
                payload: p.payload,
            });
        }
        for label in labels {
            posts.extend(self.post_head(&label, now));
        }
        (resolved, posts)
    }

    /// A janela fechou: tudo o que era dela vale a escolha segura.
    pub fn window_gone(&mut self, label: &str) -> Vec<Resolved<T>> {
        self.ready.remove(label);
        self.ready_at.remove(label);
        self.queue.remove(label);
        let ids: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, p)| p.label == label)
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| {
                let p = self.pending.remove(&id)?;
                Some(Resolved {
                    id,
                    label: p.label,
                    choice: p.question.safe,
                    remember: false,
                    cause: Cause::Cancelled,
                    payload: p.payload,
                })
            })
            .collect()
    }

    /// App bloqueado: todas valem a escolha segura e os pop-ups fecham.
    pub fn cancel_all(&mut self) -> (Vec<Resolved<T>>, Vec<Post>) {
        let ids: Vec<String> = self.pending.keys().cloned().collect();
        let mut resolved = Vec::new();
        let mut posts = Vec::new();
        // As filas saem primeiro, para nenhuma pergunta seguinte ser enviada.
        self.queue.clear();
        for id in ids {
            let Some(p) = self.pending.remove(&id) else {
                continue;
            };
            if p.posted && self.ready.contains(&p.label) {
                posts.push(Post {
                    label: p.label.clone(),
                    message: json!({ "wl": "askClose", "id": id }),
                });
            }
            resolved.push(Resolved {
                id,
                label: p.label,
                choice: p.question.safe,
                remember: false,
                cause: Cause::Cancelled,
                payload: p.payload,
            });
        }
        (resolved, posts)
    }

    /// Tempo esgotado e páginas que não confirmaram a pergunta a tempo.
    pub fn tick(&mut self, now: u64) -> Tick<T> {
        let mut out = Tick {
            resolved: Vec::new(),
            native: Vec::new(),
            posts: Vec::new(),
        };
        let expired: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, p)| {
                p.question.ttl_ms.is_some_and(|ttl| now >= p.created + ttl)
                    || p.hidden_since
                        .zip(p.question.hidden_ttl_ms)
                        .is_some_and(|(since, ttl)| now >= since + ttl)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            let Some(safe) = self.pending.get(&id).map(|p| p.question.safe.clone()) else {
                continue;
            };
            let (resolved, posts) = self.finish(&id, safe, false, Cause::Expired, now);
            out.resolved.extend(resolved);
            out.posts.extend(posts);
        }
        let labels: Vec<String> = self.queue.keys().cloned().collect();
        for label in labels {
            let Some(id) = self.queue.get(&label).and_then(|q| q.front()).cloned() else {
                continue;
            };
            let Some(p) = self.pending.get_mut(&id) else {
                continue;
            };
            if p.native || p.shown_at.is_some() || now < p.deadline {
                continue;
            }
            p.native = true;
            // A página pode ainda processar o "ask" atrasado: o pop-up dela
            // fecha logo em seguida, e a confirmação que vier é ignorada.
            if p.posted && self.ready.contains(&label) {
                out.posts.push(Post {
                    label: label.clone(),
                    message: json!({ "wl": "askClose", "id": id }),
                });
            }
            p.posted = false;
            out.native.push(Native {
                id: id.clone(),
                label: label.clone(),
                question: p.question.clone(),
            });
            if let Some(q) = self.queue.get_mut(&label) {
                q.pop_front();
                if q.is_empty() {
                    self.queue.remove(&label);
                }
            }
            out.posts.extend(self.post_head(&label, now));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: &str = "main";
    const X: &str = "conta-0123456789abcdef0123456789abcdef";

    fn remove_question() -> Question {
        Question {
            kind: "warning",
            title: "Remover a Conta 2?".into(),
            text: "A conta sai da lista; dá para desfazer.".into(),
            buttons: vec![
                Button::new("keep", "Manter", ""),
                Button::new("remove", "Remover Conta 2", STYLE_DANGER),
            ],
            safe: "keep".into(),
            focus: "keep".into(),
            hidden_ttl_ms: Some(20_000),
            ..Question::default()
        }
    }

    fn download_question() -> Question {
        Question {
            kind: "download",
            title: "Salvar arquivo".into(),
            buttons: vec![
                Button::new("save", "Salvar em Downloads", STYLE_PRIMARY).rememberable(),
                Button::new("saveAs", "Salvar como…", "").rememberable(),
                Button::new("open", "Abrir", ""),
            ],
            safe: "cancel".into(),
            focus: "save".into(),
            check: Some("Não perguntar de novo".into()),
            file: Some(FileInfo {
                name: "foto.jpg".into(),
                size: "2,4 MB".into(),
            }),
            ttl_ms: Some(600_000),
            ..Question::default()
        }
    }

    fn ready(label: &str) -> Questions<u32> {
        let mut q = Questions::default();
        assert!(q.page_ready(label, 0).is_empty());
        q
    }

    fn done<T: std::fmt::Debug>(a: Answered<T>) -> (Resolved<T>, Vec<Post>) {
        match a {
            Answered::Done(r, p) => (r, p),
            other => panic!("esperava Done, veio {other:?}"),
        }
    }

    fn close(id: &str) -> Value {
        json!({ "wl": "askClose", "id": id })
    }

    #[test]
    fn pergunta_vai_para_a_pagina_com_id_botoes_e_escolha_segura() {
        let mut q = ready(W);
        let posts = q.ask("id1", W, remove_question(), 7, 10);
        assert_eq!(posts.len(), 1);
        let m = &posts[0].message;
        assert_eq!(posts[0].label, W);
        assert_eq!(m["wl"], "ask");
        assert_eq!(m["id"], "id1");
        assert_eq!(m["safe"], "keep");
        assert_eq!(m["focus"], "keep");
        assert_eq!(m["buttons"][1]["style"], "danger");
        assert_eq!(m["buttons"][1]["label"], "Remover Conta 2");
        assert!(m["buttons"][1].get("remember").is_none());
        assert!(m["check"].is_null());
    }

    #[test]
    fn resposta_vale_uma_vez_so() {
        let mut q = ready(W);
        q.ask("id1", W, remove_question(), 7, 0);
        assert_eq!(q.shown(W, "id1", 0), Shown::Yes);
        let (r, _) = done(q.answer(W, "id1", "remove", false, 1_000));
        assert_eq!(
            (r.choice.as_str(), r.payload, r.cause),
            ("remove", 7, Cause::Page)
        );
        assert!(matches!(
            q.answer(W, "id1", "remove", false, 2_000),
            Answered::Refused
        ));
        assert!(q.is_empty());
    }

    #[test]
    fn janela_errada_id_inventado_e_escolha_fora_da_lista_sao_recusados() {
        let mut q = ready(W);
        q.page_ready(X, 0);
        q.ask("id1", W, remove_question(), 1, 0);
        q.shown(W, "id1", 0);
        assert!(matches!(
            q.answer(X, "id1", "remove", false, 5_000),
            Answered::Refused
        ));
        assert!(matches!(
            q.answer(W, "outro", "remove", false, 5_000),
            Answered::Refused
        ));
        assert!(matches!(
            q.answer(W, "id1", "apagarTudo", false, 5_000),
            Answered::Refused
        ));
        assert_eq!(q.shown(X, "id1", 0), Shown::No);
        assert!(q.contains("id1"));
    }

    #[test]
    fn escolha_perigosa_rapida_demais_volta_para_a_pagina() {
        let mut q = ready(W);
        q.ask("id1", W, remove_question(), 1, 0);
        // Sem confirmação de que apareceu: recusa e reenvia.
        match q.answer(W, "id1", "remove", false, 5_000) {
            Answered::Again(p) => assert_eq!(p[0].message["id"], "id1"),
            other => panic!("{other:?}"),
        }
        q.shown(W, "id1", 6_000);
        assert!(matches!(
            q.answer(W, "id1", "remove", false, 6_100),
            Answered::Again(_)
        ));
        q.shown(W, "id1", 6_200);
        let (r, _) = done(q.answer(W, "id1", "remove", false, 6_200 + MIN_DANGER_MS));
        assert_eq!(r.choice, "remove");
        // A escolha segura não espera.
        q.ask("id2", W, remove_question(), 2, 7_000);
        let (r, _) = done(q.answer(W, "id2", "keep", false, 7_001));
        assert_eq!(r.choice, "keep");
    }

    #[test]
    fn script_da_pagina_consegue_responder_e_isso_esta_dito() {
        // Nada aqui prova clique: um script que confirma o pop-up e espera o
        // prazo mínimo tem a resposta aceita. Por isso remover conta vai para
        // a lixeira (veja accounts::tests, confirmacao_forjada_de_remocao_*)
        // e "Abrir" nunca fica lembrado (abrir_nunca_fica_lembrado).
        let mut q = ready(W);
        q.ask("id1", W, remove_question(), 1, 0);
        q.shown(W, "id1", 100);
        let (r, _) = done(q.answer(W, "id1", "remove", false, 100 + MIN_DANGER_MS));
        assert_eq!((r.choice.as_str(), r.cause), ("remove", Cause::Page));
    }

    #[test]
    fn escolha_segura_vale_mesmo_sem_botao() {
        let mut q = ready(W);
        q.ask("d1", W, download_question(), 1, 0);
        let (r, _) = done(q.answer(W, "d1", "cancel", true, 10));
        assert_eq!((r.choice.as_str(), r.remember), ("cancel", false));
    }

    #[test]
    fn lembrar_so_vale_com_a_caixa_e_botao_lembravel() {
        let mut q = ready(W);
        q.ask("d1", W, download_question(), 1, 0);
        q.shown(W, "d1", 5);
        let (r, _) = done(q.answer(W, "d1", "save", true, 10));
        assert!(r.remember);
        q.ask("d2", W, download_question(), 2, 20);
        q.shown(W, "d2", 25);
        let (r, _) = done(q.answer(W, "d2", "saveAs", true, 30));
        assert!(r.remember);
        q.ask("r1", W, remove_question(), 1, 0);
        q.shown(W, "r1", 5);
        let (r, _) = done(q.answer(W, "r1", "keep", true, 10));
        assert!(!r.remember);
    }

    #[test]
    fn abrir_nunca_fica_lembrado() {
        // Pop-up da página (clique de verdade ou script, tanto faz) e caixa
        // do Windows: "Abrir" vale só desta vez, mesmo com a caixa marcada.
        let mut q = ready(W);
        q.ask("d1", W, download_question(), 1, 0);
        q.shown(W, "d1", 10);
        let (r, _) = done(q.answer(W, "d1", "open", true, 20));
        assert_eq!((r.choice.as_str(), r.remember), ("open", false));
        let n = q.ask_native("d2", W, download_question(), 2, 30);
        let (r, _) = q.answer_native(&n.id, "open", true, 40).unwrap();
        assert_eq!((r.choice.as_str(), r.remember), ("open", false));
        let dq = download_question();
        assert!(!dq.can_remember("open"));
        assert!(dq.can_remember("save") && dq.can_remember("saveAs"));
        // A página fica sabendo quais botões a caixa lembra.
        let m = dq.message("x");
        assert_eq!(m["buttons"][0]["remember"], true);
        assert_eq!(m["buttons"][1]["remember"], true);
        assert!(m["buttons"][2].get("remember").is_none());
    }

    #[test]
    fn fila_por_janela_uma_por_vez() {
        let mut q = ready(W);
        q.page_ready(X, 0);
        assert_eq!(q.ask("a", W, download_question(), 1, 0).len(), 1);
        assert!(
            q.ask("b", W, download_question(), 2, 0).is_empty(),
            "a segunda espera"
        );
        assert_eq!(
            q.ask("c", X, download_question(), 3, 0).len(),
            1,
            "outra janela tem fila própria"
        );
        assert_eq!(q.queued(W), vec!["a".to_string(), "b".to_string()]);
        // A segunda ainda não foi enviada: responder por ela é recusado.
        assert!(matches!(
            q.answer(W, "b", "save", false, 1),
            Answered::Refused
        ));
        let (_, posts) = done(q.answer(W, "a", "save", false, 1));
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].message["id"], "b");
        assert_eq!(posts[0].label, W);
    }

    #[test]
    fn pagina_que_recarrega_recebe_a_pergunta_de_novo() {
        let mut q = ready(W);
        q.ask("a", W, download_question(), 1, 0);
        q.shown(W, "a", 100);
        q.page_gone(W, 200);
        assert!(
            matches!(q.answer(W, "a", "save", false, 300), Answered::Refused),
            "página antiga não responde"
        );
        let posts = q.page_ready(W, 1_000);
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].message["id"], "a");
        assert!(q.page_ready(W, 1_100).is_empty(), "não duplica");
        let (r, _) = done(q.answer(W, "a", "save", false, 1_200));
        assert_eq!(r.choice, "save");
    }

    #[test]
    fn pagina_ainda_nao_pronta_recebe_ao_ficar_pronta() {
        let mut q: Questions<u32> = Questions::default();
        assert!(q.ask("a", W, download_question(), 1, 0).is_empty());
        let posts = q.page_ready(W, 50);
        assert_eq!(posts[0].message["id"], "a");
    }

    #[test]
    fn janela_fechada_vale_a_escolha_segura() {
        let mut q = ready(W);
        q.page_ready(X, 0);
        q.ask("a", W, download_question(), 1, 0);
        q.ask("b", W, download_question(), 2, 0);
        q.ask("c", X, remove_question(), 3, 0);
        let mut gone = q.window_gone(W);
        gone.sort_by_key(|r| r.payload);
        assert_eq!(gone.len(), 2);
        assert!(gone
            .iter()
            .all(|r| r.choice == "cancel" && r.cause == Cause::Cancelled));
        assert!(!q.is_ready(W));
        assert!(q.contains("c"));
    }

    #[test]
    fn bloqueio_cancela_tudo_e_fecha_os_popups() {
        let mut q = ready(W);
        q.ask("a", W, download_question(), 1, 0);
        q.ask("b", W, download_question(), 2, 0);
        q.ask("r", W, remove_question(), 3, 0);
        let (resolved, posts) = q.cancel_all();
        assert_eq!(resolved.len(), 3);
        assert!(resolved.iter().all(|r| r.cause == Cause::Cancelled));
        let r = resolved.iter().find(|r| r.payload == 3).unwrap();
        assert_eq!(r.choice, "keep");
        // Só a da frente estava na página; nenhuma seguinte é enviada.
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].message, close("a"));
        assert!(q.is_empty());
    }

    #[test]
    fn tempo_esgotado_vale_a_escolha_segura_e_libera_a_fila() {
        let mut q = ready(W);
        q.ask("a", W, download_question(), 1, 0);
        q.shown(W, "a", 10);
        q.ask("b", W, download_question(), 2, 500_000);
        let t = q.tick(599_999);
        assert!(t.resolved.is_empty());
        let t = q.tick(600_000);
        assert_eq!(t.resolved.len(), 1);
        assert_eq!(
            (t.resolved[0].choice.as_str(), t.resolved[0].cause),
            ("cancel", Cause::Expired)
        );
        assert_eq!(t.posts[0].message, close("a"));
        assert_eq!(t.posts[1].message["id"], "b");
        // Pergunta sem prazo (remover conta, janela na frente) não expira.
        q.page_ready(X, 0);
        q.ask("r", X, remove_question(), 3, 0);
        q.shown(X, "r", 10);
        assert!(q.tick(10_000_000).resolved.iter().all(|r| r.id != "r"));
    }

    #[test]
    fn pergunta_de_conta_em_janela_escondida_tem_prazo() {
        // Troca de conta com o pop-up "Remover Conta 2" aberto: a janela dele
        // fica escondida. Passado o prazo, vale "Manter" e quem esperava
        // (accounts::remove) fica livre para perguntar de novo na janela nova.
        let mut q = ready(W);
        q.ask("r", W, remove_question(), 1, 0);
        q.ask("d", W, download_question(), 2, 0);
        q.shown(W, "r", 10);
        q.window_hidden(W, 1_000);
        assert!(q.tick(1_000 + 19_999).resolved.is_empty());
        // Voltou antes do prazo: nada acontece, e o prazo recomeça depois.
        q.window_shown(W);
        assert!(q.tick(100_000).resolved.is_empty());
        q.window_hidden(W, 200_000);
        let t = q.tick(220_000);
        assert_eq!(t.resolved.len(), 1);
        assert_eq!(
            (t.resolved[0].choice.as_str(), t.resolved[0].cause),
            ("keep", Cause::Expired)
        );
        // O pop-up fecha e o download (sem prazo de escondida) vai para a
        // página, esperando a janela voltar.
        assert_eq!(t.posts[0].message, close("r"));
        assert_eq!(t.posts[1].message["id"], "d");
        assert!(q.contains("d"));
    }

    #[test]
    fn sem_confirmacao_da_pagina_vai_para_a_caixa_do_windows_e_o_popup_fecha() {
        let mut q = ready(W);
        q.ask("a", W, remove_question(), 1, 0);
        q.ask("b", W, remove_question(), 2, 0);
        // Página que acabou de ficar pronta tem mais folga.
        assert!(q.tick(ACK_FRESH_MS - 1).native.is_empty());
        let t = q.tick(ACK_FRESH_MS);
        assert_eq!(t.native.len(), 1);
        assert_eq!(t.native[0].id, "a");
        assert_eq!(t.native[0].question.title, "Remover a Conta 2?");
        // A página recebe askClose da que foi para a caixa, e a próxima.
        assert_eq!(t.posts[0].message, close("a"));
        assert_eq!(t.posts[1].message["id"], "b");
        // Sem a página confirmar, só a caixa responde.
        assert!(matches!(
            q.answer(W, "a", "remove", false, ACK_FRESH_MS + 1_000),
            Answered::Refused
        ));
        let (r, posts) = q
            .answer_native("a", "remove", false, ACK_FRESH_MS + 1_000)
            .unwrap();
        assert_eq!((r.choice.as_str(), r.cause), ("remove", Cause::Native));
        assert!(posts.is_empty(), "o askClose já foi na troca para a caixa");
        assert!(
            q.answer_native("a", "remove", false, ACK_FRESH_MS + 1_000)
                .is_none(),
            "uso único"
        );
        assert_eq!(q.shown(W, "a", ACK_FRESH_MS + 2_000), Shown::No);
    }

    #[test]
    fn confirmacao_atrasada_e_ignorada_e_a_caixa_continua() {
        // Página lenta (sincronização inicial): a confirmação chega depois de
        // a pergunta ter ido para a caixa do Windows. A caixa fica sendo a
        // única resposta; a página já recebeu askClose e não reabre nada.
        let mut q = ready(W);
        q.ask("a", W, remove_question(), 1, 0);
        let t = q.tick(ACK_FRESH_MS);
        assert_eq!(t.native[0].id, "a");
        assert_eq!(
            t.posts,
            vec![Post {
                label: W.into(),
                message: close("a")
            }]
        );
        let late = ACK_FRESH_MS + 500;
        assert_eq!(q.shown(W, "a", late), Shown::No);
        assert!(q.is_native("a"), "a caixa continua valendo");
        // Clique no pop-up atrasado (antes do askClose chegar) não vale.
        assert!(matches!(
            q.answer(W, "a", "remove", false, late + MIN_DANGER_MS),
            Answered::Refused
        ));
        let (r, posts) = q.answer_native("a", "keep", false, late + 1_000).unwrap();
        assert_eq!((r.choice.as_str(), r.cause), ("keep", Cause::Native));
        assert!(posts.is_empty(), "a página já tinha recebido askClose");
        // Depois de respondida, outra confirmação atrasada também é ignorada.
        assert_eq!(q.shown(W, "a", late + 2_000), Shown::No);
    }

    #[test]
    fn folga_maior_so_logo_depois_de_a_pagina_ficar_pronta() {
        let mut q = ready(W);
        q.ask("a", W, remove_question(), 1, FRESH_MS);
        assert!(q.tick(FRESH_MS + ACK_MS - 1).native.is_empty());
        assert_eq!(q.tick(FRESH_MS + ACK_MS).native.len(), 1);
        // Recarregou: folga maior de novo.
        q.page_gone(W, 100_000);
        q.page_ready(W, 100_000);
        q.ask("b", W, remove_question(), 2, 100_000);
        assert!(q.tick(100_000 + ACK_MS).native.is_empty());
        assert_eq!(q.tick(100_000 + ACK_FRESH_MS).native.len(), 1);
    }

    #[test]
    fn lembrar_resolve_as_outras_perguntas_de_download_da_fila() {
        // Álbum: várias mídias de uma vez. "Não perguntar de novo" no
        // primeiro pop-up resolve os que estão esperando, em todas as janelas.
        let mut q = ready(W);
        q.page_ready(X, 0);
        q.ask("f1", W, download_question(), 1, 0);
        q.ask("f2", W, download_question(), 2, 0);
        q.ask("f3", W, download_question(), 3, 0);
        q.ask("x1", X, download_question(), 4, 0);
        q.ask("r", X, remove_question(), 5, 0);
        q.shown(W, "f1", 10);
        let (r, posts) = done(q.answer(W, "f1", "save", true, 210));
        assert!(r.remember);
        assert_eq!(posts[0].message["id"], "f2", "a fila andou para f2");
        let (mut settled, posts) = q.settle(
            |question| (question.kind == "download").then(|| "save".to_string()),
            220,
        );
        settled.sort_by_key(|r| r.payload);
        let got: Vec<(u32, &str)> = settled
            .iter()
            .map(|r| (r.payload, r.choice.as_str()))
            .collect();
        assert_eq!(got, vec![(2, "save"), (3, "save"), (4, "save")]);
        assert!(settled
            .iter()
            .all(|r| r.cause == Cause::Settled && !r.remember));
        // Os pop-ups na página fecham; a pergunta de conta continua e vai
        // para a página de X (sem pop-ups de download no meio).
        let mut closes: Vec<String> = posts
            .iter()
            .filter(|p| p.message["wl"] == "askClose")
            .map(|p| p.message["id"].as_str().unwrap().to_string())
            .collect();
        closes.sort();
        assert_eq!(closes, ["f2", "x1"]);
        let asks: Vec<&Value> = posts
            .iter()
            .filter(|p| p.message["wl"] == "ask")
            .map(|p| &p.message)
            .collect();
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0]["id"], "r");
        assert_eq!(q.queued(W), Vec::<String>::new());
        assert_eq!(q.queued(X), vec!["r".to_string()]);
    }

    #[test]
    fn pagina_que_recarrega_nao_devolve_pergunta_que_esta_na_caixa_do_windows() {
        let mut q = ready(W);
        q.ask("a", W, remove_question(), 1, 0);
        assert_eq!(q.tick(ACK_FRESH_MS).native.len(), 1);
        q.page_gone(W, ACK_FRESH_MS + 1);
        assert!(q.page_ready(W, ACK_FRESH_MS + 2).is_empty());
        assert_eq!(q.shown(W, "a", ACK_FRESH_MS + 3), Shown::No);
        assert!(q
            .answer_native("a", "keep", false, ACK_FRESH_MS + 4)
            .is_some());
    }

    #[test]
    fn pergunta_mostrada_nao_vai_para_a_caixa_do_windows() {
        let mut q = ready(W);
        q.ask("a", W, remove_question(), 1, 0);
        q.shown(W, "a", 100);
        assert!(q.tick(ACK_MS * 10).native.is_empty());
    }

    #[test]
    fn pagina_que_nao_volta_depois_de_recarregar_vai_para_a_caixa_do_windows() {
        let mut q = ready(W);
        q.ask("a", W, download_question(), 1, 0);
        q.shown(W, "a", 100);
        q.page_gone(W, 1_000);
        assert!(q.tick(1_000 + RELOAD_GRACE_MS - 1).native.is_empty());
        let t = q.tick(1_000 + RELOAD_GRACE_MS);
        assert_eq!(t.native.len(), 1);
        assert!(t.posts.is_empty(), "página fora do ar não recebe nada");
    }

    #[test]
    fn caixa_do_windows_direta_e_botao_desconhecido_vira_seguro() {
        let mut q: Questions<u32> = Questions::default();
        let n = q.ask_native("a", W, download_question(), 1, 0);
        assert_eq!(n.question.safe, "cancel");
        assert_eq!(q.place("a"), Some((W, true)));
        assert!(
            q.tick(ACK_MS * 2).native.is_empty(),
            "não é devolvida de novo"
        );
        let (r, _) = q.answer_native("a", "???", true, 5).unwrap();
        assert_eq!((r.choice.as_str(), r.remember), ("cancel", false));
        let n2 = q.ask_native("b", W, download_question(), 2, 0);
        let (r, _) = q.answer_native(&n2.id, "save", true, 5).unwrap();
        assert!(r.remember && r.choice == "save");
    }

    #[test]
    fn host_desiste_fecha_o_popup_e_manda_a_proxima() {
        let mut q = ready(W);
        q.ask("a", W, download_question(), 1, 0);
        q.ask("b", W, download_question(), 2, 0);
        assert_eq!(q.place("a"), Some((W, false)));
        let (r, posts) = q.cancel("a", 5).unwrap();
        assert_eq!(r.choice, "cancel");
        assert_eq!(posts[0].message, close("a"));
        assert_eq!(posts[1].message["id"], "b");
        assert!(q.cancel("a", 5).is_none());
        assert_eq!(q.place("a"), None);
    }

    #[test]
    fn id_repetido_nao_substitui_a_pergunta() {
        let mut q = ready(W);
        q.ask("a", W, download_question(), 1, 0);
        assert!(q.ask("a", W, remove_question(), 2, 0).is_empty());
        let (r, _) = done(q.answer(W, "a", "save", false, 1));
        assert_eq!(r.payload, 1);
    }
}
