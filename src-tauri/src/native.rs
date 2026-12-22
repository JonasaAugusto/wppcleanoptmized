//! Caixas e ações do próprio Windows: "Salvar como", seletor de pasta, abrir
//! um arquivo, mostrá-lo na pasta e a caixa de pergunta em português usada só
//! quando não há página pronta para mostrar o pop-up do app.
//!
//! Tudo aqui roda numa thread própria (`spawn_sta`), nunca na thread da
//! interface: uma caixa modal aberta nela rodaria um laço de mensagens
//! aninhado, e o WebView2 poderia entregar outro download ou outra mensagem
//! da página no meio de um tratamento que ainda não terminou. A janela do app
//! é passada como dona (o Windows a desabilita enquanto a caixa está aberta) e
//! o WhatsApp continua rodando. `Dialog::close` fecha a caixa de fora,
//! quando o app é bloqueado ou a janela da conta fecha.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::{
    TaskDialogIndirect, TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION,
    TDF_POSITION_RELATIVE_TO_WINDOW, TDF_USE_COMMAND_LINKS, TD_INFORMATION_ICON, TD_WARNING_ICON,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::Common::{COMDLG_FILTERSPEC, ITEMIDLIST};
use windows::Win32::UI::Shell::{
    FOLDERID_Downloads, FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog,
    ILCreateFromPathW, ILFree, IShellItem, SHCreateItemFromParsingName, SHGetKnownFolderPath,
    SHOpenFolderAndSelectItems, ShellExecuteW, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT,
    FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, KF_FLAG_DEFAULT, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, GetForegroundWindow, IsWindowVisible, PostMessageW, SW_SHOWNORMAL, WM_CLOSE,
};
use windows_core::{BOOL, PCWSTR, PWSTR};

/// Identificador do primeiro botão próprio da caixa de pergunta.
const FIRST_BUTTON: i32 = 100;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Lê e libera um texto alocado pelo COM.
unsafe fn take_co_string(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: texto terminado em zero devolvido pelo Windows; liberado logo depois.
    let value = unsafe { text.to_string().ok() };
    unsafe { CoTaskMemFree(Some(text.0 as *const _)) };
    value
}

/// Roda `task` numa thread nova, com o COM em modo de apartamento único
/// (o que as caixas do Shell exigem).
pub fn spawn_sta<F: FnOnce() + Send + 'static>(task: F) {
    std::thread::spawn(move || {
        // SAFETY: inicialização do COM desta thread, desfeita ao terminar.
        let init =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        task();
        if init.is_ok() {
            unsafe { CoUninitialize() };
        }
    });
}

fn current_thread_id() -> u32 {
    // SAFETY: sem argumentos.
    unsafe { GetCurrentThreadId() }
}

/// Fecha (como o X) as janelas visíveis abertas por uma thread: a caixa
/// "Salvar como" ou a de pergunta (as ocultas do COM ficam).
fn close_thread_windows(thread_id: u32) {
    unsafe extern "system" fn close(hwnd: HWND, _: LPARAM) -> BOOL {
        // SAFETY: janela que o Windows acabou de enumerar.
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        true.into()
    }
    // SAFETY: callback sem estado; o lparam não é usado.
    let _ = unsafe { EnumThreadWindows(thread_id, Some(close), LPARAM(0)) };
}

/// Caixa do Windows aberta (ou prestes a abrir) numa thread de `spawn_sta`.
/// Registrada antes de a caixa existir; por isso fechar de fora insiste até
/// a thread avisar que a caixa terminou (`finished`), e uma caixa que abre
/// logo depois do pedido também fecha, em vez de ficar órfã por cima da tela
/// de senha. Enquanto a thread vive, o id dela não é reaproveitado.
pub struct Dialog {
    thread: u32,
    done: AtomicBool,
}

impl Dialog {
    /// Da thread que vai abrir a caixa.
    pub fn current() -> Arc<Self> {
        Arc::new(Self {
            thread: current_thread_id(),
            done: AtomicBool::new(false),
        })
    }

    /// A caixa fechou (chamar na thread dela, depois de a caixa voltar).
    pub fn finished(&self) {
        self.done.store(true, Ordering::SeqCst);
    }

    /// Fecha a caixa de fora, de qualquer thread, sem esperar.
    pub fn close(self: &Arc<Self>) {
        let dialog = Arc::clone(self);
        std::thread::spawn(move || {
            let start = Instant::now();
            while !dialog.done.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(10) {
                close_thread_windows(dialog.thread);
                std::thread::sleep(Duration::from_millis(100));
            }
        });
    }
}

/// Há quantos ms houve entrada no Windows (GetLastInputInfo: tecla, clique
/// ou só movimento do mouse) e se a janela `hwnd` é a da frente. É só um
/// sinal de que há alguém diante do computador; não prova clique em nada.
pub fn input_proof(hwnd: Option<isize>) -> (Option<u64>, bool) {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: estrutura válida com cbSize preenchido; sem argumentos.
    let age = unsafe {
        GetLastInputInfo(&mut info)
            .as_bool()
            .then(|| u64::from(GetTickCount().wrapping_sub(info.dwTime)))
    };
    // SAFETY: só consulta.
    let front = unsafe { GetForegroundWindow() };
    let foreground = hwnd.is_some_and(|h| !front.is_invalid() && front.0 as isize == h);
    (age, foreground)
}

/// A janela existe e está visível (dona útil para uma caixa).
pub fn visible_owner(hwnd: isize) -> Option<HWND> {
    let hwnd = HWND(hwnd as *mut _);
    // SAFETY: só consulta; janela inválida devolve falso.
    (!hwnd.is_invalid() && unsafe { IsWindowVisible(hwnd) }.as_bool()).then_some(hwnd)
}

/// Pasta Downloads do Windows (onde ela estiver).
pub fn downloads_folder() -> Option<PathBuf> {
    // SAFETY: o texto devolvido é liberado em take_co_string.
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        take_co_string(path).map(PathBuf::from)
    }
}

/// Caixa de pergunta em português, com os botões do app. Devolve o índice do
/// botão escolhido (None = Esc ou fechar) e a caixa "Não perguntar de novo".
/// Rótulo com uma segunda linha ("Salvar como…\nEscolha a pasta e o nome")
/// vira botão grande, com a explicação embaixo.
pub fn task_dialog(
    owner: Option<HWND>,
    warning: bool,
    title: &str,
    text: &str,
    buttons: &[String],
    default: usize,
    check: Option<&str>,
) -> (Option<usize>, bool) {
    let caption = wide(crate::APP_NAME);
    let main = wide(title);
    let content = wide(text);
    let check = check.map(wide);
    let labels: Vec<Vec<u16>> = buttons.iter().map(|b| wide(b)).collect();
    let specs: Vec<TASKDIALOG_BUTTON> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| TASKDIALOG_BUTTON {
            nButtonID: FIRST_BUTTON + i as i32,
            pszButtonText: PCWSTR(label.as_ptr()),
        })
        .collect();
    let links = buttons.iter().any(|b| b.contains('\n'));
    let mut flags = TDF_ALLOW_DIALOG_CANCELLATION;
    if owner.is_some() {
        flags |= TDF_POSITION_RELATIVE_TO_WINDOW;
    }
    if links {
        flags |= TDF_USE_COMMAND_LINKS;
    }
    let mut config = TASKDIALOGCONFIG {
        cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: owner.unwrap_or_default(),
        dwFlags: flags,
        pszWindowTitle: PCWSTR(caption.as_ptr()),
        pszMainInstruction: PCWSTR(main.as_ptr()),
        pszContent: PCWSTR(content.as_ptr()),
        cButtons: specs.len() as u32,
        pButtons: specs.as_ptr(),
        nDefaultButton: FIRST_BUTTON + default as i32,
        pszVerificationText: check
            .as_ref()
            .map_or(PCWSTR::null(), |c| PCWSTR(c.as_ptr())),
        ..Default::default()
    };
    config.Anonymous1.pszMainIcon = if warning {
        TD_WARNING_ICON
    } else {
        TD_INFORMATION_ICON
    };
    let mut pressed = 0i32;
    let mut checked = BOOL(0);
    // SAFETY: todos os textos e a lista de botões vivem até o fim da chamada.
    let result =
        unsafe { TaskDialogIndirect(&config, Some(&mut pressed), None, Some(&mut checked)) };
    if let Err(error) = result {
        eprintln!("falha ao mostrar a caixa de pergunta: {error}");
        return (None, false);
    }
    let index = usize::try_from(pressed - FIRST_BUTTON)
        .ok()
        .filter(|i| *i < buttons.len());
    (index, checked.as_bool())
}

/// Identidade própria da caixa "Salvar como" dos downloads: o Windows guarda
/// a última pasta usada nela separada das outras caixas do app.
const SAVE_AS_CLIENT: windows_core::GUID =
    windows_core::GUID::from_u128(0x5f0c2a1e_8d4b_4f7a_9b1e_3c6d2e7a1b33);

/// Caixa "Salvar como" do Windows. `None` = cancelada. Abre na última pasta
/// usada nela (o Windows lembra); na primeira vez, em `folder`. Pede
/// confirmação do próprio Windows para substituir um arquivo que já existe.
pub fn save_as(owner: Option<HWND>, folder: &Path, name: &str) -> Option<PathBuf> {
    let filters = crate::download_name::filters_for(name);
    let texts: Vec<(Vec<u16>, Vec<u16>)> = filters
        .iter()
        .map(|(label, spec)| (wide(label), wide(spec)))
        .collect();
    let specs: Vec<COMDLG_FILTERSPEC> = texts
        .iter()
        .map(|(label, spec)| COMDLG_FILTERSPEC {
            pszName: PCWSTR(label.as_ptr()),
            pszSpec: PCWSTR(spec.as_ptr()),
        })
        .collect();
    let (_, ext) = crate::download_name::split_ext(name);
    let ext = wide(ext);
    let file = wide(name);
    let folder = wide_path(folder);
    // SAFETY: COM na thread STA de quem chamou; os buffers vivem até o fim.
    let result = unsafe {
        (|| -> windows_core::Result<PathBuf> {
            let dialog: IFileSaveDialog =
                CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            let options = dialog.GetOptions()?;
            dialog.SetOptions(
                options | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT | FOS_PATHMUSTEXIST,
            )?;
            dialog.SetFileTypes(&specs)?;
            let _ = dialog.SetClientGuid(&SAVE_AS_CLIENT);
            if let Ok(item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(folder.as_ptr()), None)
            {
                dialog.SetDefaultFolder(&item)?;
            }
            dialog.SetFileName(PCWSTR(file.as_ptr()))?;
            if ext.len() > 1 {
                dialog.SetDefaultExtension(PCWSTR(ext.as_ptr()))?;
            }
            dialog.Show(owner)?;
            let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            take_co_string(path)
                .map(PathBuf::from)
                .ok_or_else(|| windows_core::Error::from_hresult(windows_core::HRESULT(-1)))
        })()
    };
    result.ok()
}

/// Seletor de pasta do Windows. `None` = cancelado.
pub fn pick_folder(owner: Option<HWND>, start: &Path) -> Option<PathBuf> {
    let start = wide_path(start);
    let title = wide("Pasta padrão dos downloads");
    // SAFETY: COM na thread STA de quem chamou; os buffers vivem até o fim.
    let result = unsafe {
        (|| -> windows_core::Result<PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let options = dialog.GetOptions()?;
            dialog
                .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)?;
            dialog.SetTitle(PCWSTR(title.as_ptr()))?;
            if let Ok(item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(start.as_ptr()), None)
            {
                dialog.SetFolder(&item)?;
            }
            dialog.Show(owner)?;
            let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            take_co_string(path)
                .map(PathBuf::from)
                .ok_or_else(|| windows_core::Error::from_hresult(windows_core::HRESULT(-1)))
        })()
    };
    result.ok()
}

/// Abre o arquivo com o programa padrão do Windows.
pub fn open_file(owner: Option<HWND>, path: &Path) -> bool {
    let file = wide_path(path);
    let dir = path.parent().map(wide_path);
    let verb = wide("open");
    // SAFETY: buffers terminados em zero que vivem até o fim da chamada.
    let result = unsafe {
        ShellExecuteW(
            owner,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            SW_SHOWNORMAL,
        )
    };
    // Acima de 32 = sucesso (contrato do ShellExecute).
    result.0 as isize > 32
}

/// Abre o Explorador na pasta do arquivo, com ele selecionado.
pub fn show_in_folder(path: &Path) -> bool {
    let file = wide_path(path);
    // SAFETY: o PIDL criado é liberado com ILFree; COM inicializado pela thread.
    unsafe {
        let pidl: *mut ITEMIDLIST = ILCreateFromPathW(PCWSTR(file.as_ptr()));
        if pidl.is_null() {
            return false;
        }
        let ok = SHOpenFolderAndSelectItems(pidl, None, 0).is_ok();
        ILFree(Some(pidl));
        ok
    }
}
