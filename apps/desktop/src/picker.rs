use std::{path::PathBuf, sync::mpsc};

pub struct Picker {
    pub epoch: u64,
    result: mpsc::Receiver<Option<PathBuf>>,
    cancel: mpsc::Sender<()>,
}
impl Picker {
    pub fn start(epoch: u64, wake: spotilyrics_client::Wake) -> Self {
        let (cancel, rx) = mpsc::channel();
        let (tx, result) = mpsc::channel();
        std::thread::spawn(move || {
            if tx.send(pick(rx)).is_ok() {
                wake();
            }
        });
        Self {
            epoch,
            result,
            cancel,
        }
    }
    pub fn take(dialog: &mut Option<Self>) -> Option<(u64, PathBuf)> {
        let picker = dialog.as_ref()?;
        let path = match picker.result.try_recv() {
            Ok(path) => path,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        let epoch = picker.epoch;
        *dialog = None;
        path.map(|path| (epoch, path))
    }
}
impl Drop for Picker {
    fn drop(&mut self) {
        let _ = self.cancel.send(());
    }
}
fn pick(_cancel: mpsc::Receiver<()>) -> Option<PathBuf> {
    // An unsandboxed X11 session can have xdg-desktop-portal running but
    // no FileChooser backend. Use the local GTK picker when installed.
    #[cfg(target_os = "linux")]
    if std::env::var_os("FLATPAK_ID").is_none() && std::env::var_os("SNAP").is_none() {
        use std::{
            os::unix::ffi::OsStringExt,
            process::{Command, Stdio},
            time::Duration,
        };
        if let Ok(mut process)=Command::new("zenity")
            .env("GDK_DEBUG", "no-portals").env("GTK_USE_PORTAL","0")
            .args(["--file-selection","--title=导入本地歌词","--file-filter=同步歌词 | *.lys *.yrc *.ttml *.qrc *.krc *.lyl *.lrc *.txt *.LYS *.YRC *.TTML *.QRC *.KRC *.LYL *.LRC *.TXT","--file-filter=全部文件 | *"])
            .stdin(Stdio::null()).stdout(Stdio::piped()).spawn(){
            loop{
                match process.try_wait(){
                    Ok(Some(status)) if status.success()=>{
                        let mut bytes=process.wait_with_output().ok()?.stdout;
                        if bytes.last()==Some(&b'\n'){bytes.pop();}
                        return (!bytes.is_empty()).then(||std::ffi::OsString::from_vec(bytes).into());
                    }
                    Ok(Some(status)) if status.code()==Some(1)=>return None,
                    Ok(None)=>if !matches!(_cancel.recv_timeout(Duration::from_millis(90)),Err(mpsc::RecvTimeoutError::Timeout)){
                        let _=process.kill();let _=process.wait();return None;
                    },
                    _=>break,
                }
            }
        }
    }
    rfd::FileDialog::new()
        .set_title("导入本地歌词")
        .add_filter(
            "同步歌词",
            &["lys", "yrc", "ttml", "qrc", "krc", "lyl", "lrc", "txt"],
        )
        .add_filter("全部文件", &["*"])
        .pick_file()
}
