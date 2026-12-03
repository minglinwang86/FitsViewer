//! Same-user native window mailboxes. Never enumerate or signal arbitrary processes.
//! 同一用户下的查看窗口消息；只请求自有窗口正常退出，不终止 Jupyter 或按进程名杀程序。
use std::{fs::{self,OpenOptions},io::{Read,Write},path::{Path,PathBuf},sync::{Arc,atomic::{AtomicU64,Ordering}},time::{Duration,Instant,SystemTime,UNIX_EPOCH}};
use serde::{Deserialize,Serialize};
use fitsviewer_web::{WindowControl,WindowEvent};

const LIMIT:u64=32*1024;
const REQUEST_MS: u64 = 2_500;
const ACK_GRACE: Duration = Duration::from_millis(120);
const MAILBOX: &str = "fitsviewer-native-window";
const CLAIMED_OPEN_SCHEMA: u8 = 2;
const LIVE_HEARTBEAT_MS: u64 = 10_000;
const REAP_HEARTBEAT_MS: u64 = 60_000;
fn now()->u64{SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64}
fn identifier(value:&str)->bool{value.len()==32 && value.bytes().all(|c|c.is_ascii_hexdigit())}
fn plain(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
    }
    #[cfg(not(windows))]
    {
        !metadata.file_type().is_symlink()
    }
}
fn read<T:serde::de::DeserializeOwned>(path:&Path)->Result<T,String>{
    let metadata = fs::symlink_metadata(path).map_err(|e|e.to_string())?;
    if !metadata.is_file() || !plain(&metadata){return Err("Window mailbox entry must be a regular file".into());}
    let file=fs::File::open(path).map_err(|e|e.to_string())?;
    if file.metadata().map_err(|e|e.to_string())?.len()>LIMIT{return Err("Window command exceeds its limit".into());}
    serde_json::from_reader(file.take(LIMIT+1)).map_err(|e|e.to_string())
}
fn write_new(path:&Path,value:&impl Serialize)->Result<(),String>{
    let bytes=serde_json::to_vec(value).map_err(|e|e.to_string())?;if bytes.len() as u64>LIMIT{return Err("Window command exceeds its limit".into());}
    let mut options=OpenOptions::new();options.write(true).create_new(true);
    #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;options.mode(0o600);}
    // Publish only a complete message. Polling must never consume a partially
    // written request; a hard link also preserves create-new semantics.
    let pending=path.with_file_name(format!("{}.pending",uuid::Uuid::new_v4().simple()));
    let result=(||{
        let mut file=options.open(&pending).map_err(|e|e.to_string())?;
        file.write_all(&bytes).map_err(|e|e.to_string())?;drop(file);
        fs::hard_link(&pending,path).map_err(|e|e.to_string())
    })();
    let _=fs::remove_file(pending);result
}
fn replace_state(path:&Path,value:&impl Serialize)->Result<(),String>{
    let pending=path.with_file_name(format!("{}.pending",uuid::Uuid::new_v4().simple()));
    let result=(||{write_new(&pending,value)?;fs::rename(&pending,path).map_err(|e|e.to_string())})();
    let _=fs::remove_file(pending);result
}
fn message_file(path:&Path)->bool{
    path.file_stem().and_then(|s|s.to_str()).is_some_and(identifier)
        && matches!(path.extension().and_then(|s|s.to_str()),Some("request"|"claimed"|"withdrawn"|"ack"|"pending"))
}
fn remove_expired_messages(directory:&Path){
    if let Ok(entries)=fs::read_dir(directory){for entry in entries.flatten(){
        let path=entry.path();
        if message_file(&path) && entry.metadata().ok().is_some_and(|metadata| {
            metadata.is_file() && plain(&metadata) && metadata.modified().ok()
                .and_then(|time|time.elapsed().ok()).is_some_and(|age|age>Duration::from_secs(10))
        }){
            let _=fs::remove_file(path);
        }
    }}
}
#[derive(Serialize,Deserialize)]
struct State {
    schema: u8,
    heartbeat: u64,
    focused: u64,
    #[serde(default)]
    local_files: bool,
    #[serde(default)]
    mailbox: Option<String>,
    #[serde(default)]
    pid: Option<u32>,
    #[cfg(target_os = "linux")]
    #[serde(default)]
    pid_namespace: Option<String>,
}

#[derive(Serialize,Deserialize)]
struct Command {
    schema: u8,
    #[serde(rename = "expires")]
    deadline_ms: u64,
    event: WindowEvent,
}

fn wait_ack(path: &Path, deadline: Instant) -> Option<bool> {
    loop {
        if let Ok(accepted) = read::<bool>(path) {
            let _ = fs::remove_file(path);
            return Some(accepted);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(30)));
    }
}

fn finish_forward(request: &Path, deadline: Instant) -> bool {
    let ack = request.with_extension("ack");
    if let Some(accepted) = wait_ack(&ack, deadline) {
        return accepted;
    }
    // Withdrawal and receipt compete to rename the same request. Only the
    // winner can fall back or queue the Open, respectively.
    let withdrawn = request.with_extension("withdrawn");
    if fs::rename(request, &withdrawn).is_ok() {
        let _ = fs::remove_file(withdrawn);
        return false;
    }
    // The receiver may be between claiming and writing its acknowledgement.
    // A missing ACK after an unsuccessful withdrawal leaves it in control.
    wait_ack(&ack, Instant::now() + ACK_GRACE).unwrap_or(true)
}

#[cfg(target_os = "linux")]
fn pid_namespace() -> Option<String> {
    let namespace = fs::read_link("/proc/self/ns/pid").ok()?;
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Some(format!("{}:{}", boot.trim(), namespace.display()))
}

fn owner_exited(state: &State) -> bool {
    let Some(pid) = state.pid.filter(|&pid| pid != 0 && pid != std::process::id()) else {
        return false;
    };
    #[cfg(windows)]
    {
        type Handle = *mut core::ffi::c_void;
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        const ERROR_INVALID_PARAMETER: i32 = 87;
        const STILL_ACTIVE: u32 = 259;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
            fn GetExitCodeProcess(process: Handle, code: *mut u32) -> i32;
            fn CloseHandle(handle: Handle) -> i32;
        }

        // Only query the positive PID supplied by the mailbox owner.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return std::io::Error::last_os_error().raw_os_error() == Some(ERROR_INVALID_PARAMETER);
        }
        let mut code = STILL_ACTIVE;
        let queried = unsafe { GetExitCodeProcess(process, &mut code) };
        unsafe { CloseHandle(process); }
        queried != 0 && code != STILL_ACTIVE
    }
    #[cfg(target_os = "linux")]
    {
        let local_pid = std::process::id().to_string();
        if state.pid_namespace.is_none() || state.pid_namespace != pid_namespace()
            || fs::read_link("/proc/self").ok().as_deref() != Some(Path::new(&local_pid))
        {
            return false;
        }
        // A filtered or unavailable procfs cannot prove a PID is absent.
        let Ok(mounts) = fs::read_to_string("/proc/self/mounts") else { return false; };
        let mut proc_mounts = mounts.lines().filter_map(|line| {
            let mut fields = line.split_whitespace();
            fields.next()?;
            if fields.next()? == "/proc" && fields.next()? == "proc" { fields.next() } else { None }
        });
        if !proc_mounts.next().is_some_and(|options| options.split(',').all(|option| {
            !option.starts_with("hidepid=") || matches!(option, "hidepid=0" | "hidepid=off")
        })) || proc_mounts.next().is_some() {
            return false;
        }
        fs::symlink_metadata(format!("/proc/{pid}"))
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = pid;
        false
    }
}

fn clean_mailbox(directory: &Path) {
    if !fs::symlink_metadata(directory).is_ok_and(|m| m.is_dir() && plain(&m)) {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else { return; };
    let mut messages = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else { return; };
        let path = entry.path();
        if !entry.metadata().is_ok_and(|m| m.is_file() && plain(&m)) {
            return;
        }
        if message_file(&path) {
            messages.push(path);
        } else if entry.file_name() != "state.json" {
            return;
        }
    }
    for message in messages {
        if fs::remove_file(message).is_err_and(|error| error.kind() != std::io::ErrorKind::NotFound) {
            return;
        }
    }
    let _ = fs::remove_file(directory.join("state.json"));
    let _ = fs::remove_dir(directory);
}

pub struct Instance{
    root:PathBuf,path:PathBuf,updated:AtomicU64,focused:AtomicU64,local_files:bool,
    #[cfg(target_os = "linux")]
    pid_namespace: Option<String>,
}
impl Instance{
    pub fn new(root:PathBuf)->Result<Arc<Self>,String>{
        Self::register(root,true)
    }
    pub fn remote(root:PathBuf)->Result<Arc<Self>,String>{Self::register(root,false)}
    fn register(root:PathBuf,local_files:bool)->Result<Arc<Self>,String>{
        fs::create_dir_all(&root).map_err(|e|e.to_string())?;
        if !plain(&fs::symlink_metadata(&root).map_err(|e|e.to_string())?){return Err("Window registry cannot be a symbolic link or reparse point".into());}
        #[cfg(unix)]{use std::os::unix::fs::PermissionsExt;fs::set_permissions(&root,fs::Permissions::from_mode(0o700)).map_err(|e|e.to_string())?;}
        let path=root.join(uuid::Uuid::new_v4().simple().to_string());fs::create_dir(&path).map_err(|e|e.to_string())?;
        #[cfg(unix)]{use std::os::unix::fs::PermissionsExt;fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).map_err(|e|e.to_string())?;}
        let instance=Arc::new(Self{
            root,path,updated:AtomicU64::new(0),focused:AtomicU64::new(now()),local_files,
            #[cfg(target_os = "linux")]
            pid_namespace: pid_namespace(),
        });instance.touch(true)?;Ok(instance)
    }
    fn touch(&self,focused:bool)->Result<(),String>{
        let time=now();if focused{self.focused.store(time,Ordering::Release);}
        if time.saturating_sub(self.updated.load(Ordering::Acquire))<1000{return Ok(());}
        replace_state(&self.path.join("state.json"),&State{
            schema:1,heartbeat:time,focused:self.focused.load(Ordering::Acquire),local_files:self.local_files,
            mailbox:Some(MAILBOX.into()),pid:Some(std::process::id()),
            #[cfg(target_os = "linux")]
            pid_namespace:self.pid_namespace.clone(),
        })?;
        self.updated.store(time,Ordering::Release);Ok(())
    }
    fn targets(root:&Path)->Vec<(PathBuf,u64,bool)>{
        let mut targets=vec![];
        if !fs::symlink_metadata(root).is_ok_and(|m| m.is_dir() && plain(&m)) {
            return targets;
        }
        let time = now();
        if let Ok(entries)=fs::read_dir(root){for entry in entries.flatten(){
            if !identifier(&entry.file_name().to_string_lossy()) || !entry.metadata().is_ok_and(|m| m.is_dir() && plain(&m)){continue;}
            let path = entry.path();
            let Ok(state) = read::<State>(&path.join("state.json")) else { continue; };
            if state.schema != 1 { continue; }
            let age = time.saturating_sub(state.heartbeat);
            if age < LIVE_HEARTBEAT_MS {
                let accepts_open = state.local_files && state.mailbox.as_deref() == Some(MAILBOX);
                targets.push((path,state.focused,accepts_open));
            } else if age >= REAP_HEARTBEAT_MS && state.mailbox.as_deref() == Some(MAILBOX)
                && owner_exited(&state)
            {
                clean_mailbox(&path);
            }
        }}targets.sort_by_key(|(_,focus,_)|std::cmp::Reverse(*focus));targets
    }
    fn send(target:&Path,event:WindowEvent)->Result<(PathBuf,Instant),String>{
        remove_expired_messages(target);
        if fs::read_dir(target).map_err(|e|e.to_string())?.take(32).count()>=32{return Err("Window command queue is full".into());}
        let path=target.join(format!("{}.request",uuid::Uuid::new_v4().simple()));
        let deadline_ms=now()+REQUEST_MS;
        let deadline=Instant::now()+Duration::from_millis(REQUEST_MS);
        let schema=if matches!(&event,WindowEvent::Open{..}){CLAIMED_OPEN_SCHEMA}else{1};
        write_new(&path,&Command{schema,deadline_ms,event})?;
        Ok((path,deadline))
    }
    pub fn forward(root:&Path,path:String,options:fitsviewer_core::LoadOptions)->bool{
        if options.validate().is_err(){return false;}
        let path=match Path::new(&path).canonicalize(){Ok(path)=>path.to_string_lossy().into_owned(),Err(_)=>return false};
        for (target,_,accepts_open) in Self::targets(root){
            if !accepts_open{continue;}
            let Ok((request,deadline))=Self::send(&target,WindowEvent::Open{path:path.clone(),options})else{continue;};
            if finish_forward(&request,deadline){return true;}
        }false
    }
    pub fn poll(&self,focused:bool)->Vec<WindowEvent>{
        let _=self.touch(focused);remove_expired_messages(&self.path);let mut events=vec![];
        if let Ok(entries)=fs::read_dir(&self.path){for entry in entries.take(32).flatten(){
            let path=entry.path();if path.extension().and_then(|s|s.to_str())!=Some("request") || !path.file_stem().and_then(|s|s.to_str()).is_some_and(identifier){continue;}
            let Ok(command)=read::<Command>(&path) else{continue;};
            let time=now();
            let open = match &command.event {
                WindowEvent::Open{path,options} if command.schema == CLAIMED_OPEN_SCHEMA
                    && self.local_files && path.len() <= 16384 && options.validate().is_ok() => true,
                WindowEvent::Exit if command.schema == 1 => false,
                _ => continue,
            };
            // Legacy Exit broadcasts remain valid for their original lifetime.
            let max_ms = if open { REQUEST_MS } else { 5_000 };
            if command.deadline_ms<=time || command.deadline_ms>time+max_ms{continue;}
            let claimed = path.with_extension("claimed");
            if fs::rename(&path, &claimed).is_err(){continue;}
            // Exit broadcasts have no waiting sender and must not leave ACKs
            // that eventually fill another window's command queue.
            if open{let _=write_new(&path.with_extension("ack"),&true);}
            events.push(command.event);
            let _=fs::remove_file(claimed);
        }}events
    }
    fn exit_all(&self)->Result<(),String>{
        let mut error=None;
        for (target,_,_) in Self::targets(&self.root){if target!=self.path{
            if let Err(failure)=Self::send(&target,WindowEvent::Exit){if error.is_none(){error=Some(failure);}}
        }}
        error.map_or(Ok(()),Err)
    }
    pub fn control(self:&Arc<Self>)->WindowControl{
        let poll=self.clone();let exit=self.clone();
        WindowControl{poll:Arc::new(move|focused|poll.poll(focused)),exit_all:Arc::new(move||exit.exit_all())}
    }
}
impl Drop for Instance{fn drop(&mut self){
    clean_mailbox(&self.path);
}}

#[cfg(test)]mod tests{
    use super::*;
    #[test]fn stale_registry_entries_do_not_hide_live_windows(){
        let root=std::env::temp_dir().join(format!("fv-registry-{}",uuid::Uuid::new_v4()));fs::create_dir(&root).unwrap();
        for n in 0..160{fs::create_dir(root.join(format!("{n:032x}"))).unwrap();}
        let last=fs::read_dir(&root).unwrap().last().unwrap().unwrap().path();
        replace_state(&last.join("state.json"),&serde_json::json!({
            "schema":1,"heartbeat":now(),"focused":now(),"local_files":true
        })).unwrap();
        let targets=Instance::targets(&root);assert_eq!(targets.len(),1);assert_eq!(targets[0].0,last);
        assert!(!targets[0].2);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]fn expired_acknowledgements_and_abandoned_writes_do_not_fill_queue(){
        let root=std::env::temp_dir().join(format!("fv-expired-{}",uuid::Uuid::new_v4()));
        let instance=Instance::new(root.clone()).unwrap();
        for suffix in ["ack","pending","request"]{for _ in 0..12{
            let path=instance.path.join(format!("{}.{suffix}",uuid::Uuid::new_v4().simple()));
            fs::write(&path,b"old").unwrap();
            fs::File::options().write(true).open(path).unwrap().set_times(fs::FileTimes::new().set_modified(SystemTime::now()-Duration::from_secs(30))).unwrap();
        }}
        let fresh=instance.path.join(format!("{}.ack",uuid::Uuid::new_v4().simple()));write_new(&fresh,&true).unwrap();
        Instance::send(&instance.path,WindowEvent::Exit).unwrap();
        assert!(matches!(instance.poll(false).as_slice(),[WindowEvent::Exit]));assert!(fresh.is_file());
        assert_eq!(fs::read_dir(&instance.path).unwrap().count(),2);
        drop(instance);assert_eq!(fs::read_dir(&root).unwrap().count(),0);fs::remove_dir(root).unwrap();
    }
    #[test]fn heartbeat_replacement_keeps_a_complete_state(){
        let root=std::env::temp_dir().join(format!("fv-heartbeat-{}",uuid::Uuid::new_v4()));
        let instance=Instance::new(root.clone()).unwrap();
        let stop=Arc::new(std::sync::atomic::AtomicBool::new(false));let reader_stop=stop.clone();let path=instance.path.join("state.json");
        let (ready_tx,ready_rx)=std::sync::mpsc::channel();
        let reader=std::thread::spawn(move||{
            let first:State=read(&path).unwrap();assert_eq!(first.schema,1);ready_tx.send(()).unwrap();let mut count=1;
            while !reader_stop.load(Ordering::Acquire){let state:State=read(&path).unwrap();assert_eq!(state.schema,1);assert!(state.local_files);count+=1;}
            count
        });
        ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        for _ in 0..100{instance.updated.store(0,Ordering::Release);instance.touch(true).unwrap();}
        stop.store(true,Ordering::Release);assert!(reader.join().unwrap()>1);
        assert_eq!(fs::read_dir(&instance.path).unwrap().count(),1);drop(instance);fs::remove_dir(root).unwrap();
    }
    #[test]fn published_messages_are_complete_and_never_replace_existing_files(){
        let root=std::env::temp_dir().join(format!("fv-publish-{}",uuid::Uuid::new_v4()));fs::create_dir(&root).unwrap();
        let path=root.join("message.request");write_new(&path,&"original").unwrap();
        assert!(write_new(&path,&"replacement").is_err());assert_eq!(read::<String>(&path).unwrap(),"original");
        assert_eq!(fs::read_dir(&root).unwrap().count(),1);fs::remove_dir_all(root).unwrap();
    }
    #[test]fn exit_broadcasts_do_not_accumulate_unclaimed_acknowledgements(){
        let root=std::env::temp_dir().join(format!("fv-exit-{}",uuid::Uuid::new_v4()));
        let first=Instance::new(root.clone()).unwrap();let second=Instance::new(root.clone()).unwrap();
        for _ in 0..40{first.exit_all().unwrap();assert!(matches!(second.poll(false).as_slice(),[WindowEvent::Exit]));}
        assert_eq!(fs::read_dir(&second.path).unwrap().count(),1);
        drop(first);drop(second);fs::remove_dir_all(root).unwrap();
    }
    #[test]fn a_full_window_queue_does_not_prevent_other_windows_exiting(){
        let root=std::env::temp_dir().join(format!("fv-broadcast-{}",uuid::Uuid::new_v4()));
        let first=Instance::new(root.clone()).unwrap();let blocked=Instance::new(root.clone()).unwrap();let healthy=Instance::new(root.clone()).unwrap();
        replace_state(&blocked.path.join("state.json"),&serde_json::json!({
            "schema":1,"heartbeat":now(),"focused":u64::MAX,"local_files":true
        })).unwrap();
        for i in 0..32{fs::write(blocked.path.join(format!("{i:032x}.ack")),b"true").unwrap();}
        assert!(first.exit_all().is_err());assert!(matches!(healthy.poll(false).as_slice(),[WindowEvent::Exit]));
        drop(first);drop(blocked);drop(healthy);fs::remove_dir_all(root).unwrap();
    }
    #[test]fn exit_targets_only_registered_windows_and_keeps_unrelated_files(){
        let root=std::env::temp_dir().join(format!("fv-windows-{}",uuid::Uuid::new_v4()));
        let first=Instance::new(root.clone()).unwrap();let second=Instance::new(root.clone()).unwrap();
        fs::write(root.join("unrelated.txt"),b"keep").unwrap();first.exit_all().unwrap();
        assert!(matches!(second.poll(false).as_slice(),[WindowEvent::Exit]));assert!(first.poll(false).is_empty());
        drop(first);drop(second);assert_eq!(fs::read(root.join("unrelated.txt")).unwrap(),b"keep");fs::remove_dir_all(root).unwrap();
    }
    #[test]fn acknowledged_open_preserves_unicode_and_load_options(){
        let root=std::env::temp_dir().join(format!("fv-windows-{}",uuid::Uuid::new_v4()));let window=Instance::new(root.clone()).unwrap();
        let source=root.join("图像.fits");fs::write(&source,b"fixture").unwrap();let target=source.to_string_lossy().into_owned();
        let thread=std::thread::spawn(move||Instance::forward(&root,target,fitsviewer_core::LoadOptions{hdu:Some(2),..Default::default()}));
        let deadline=std::time::Instant::now()+Duration::from_secs(3);let mut received=vec![];
        while received.is_empty() && std::time::Instant::now()<deadline{received=window.poll(false);std::thread::sleep(Duration::from_millis(20));}
        assert!(thread.join().unwrap());assert!(matches!(&received[0],WindowEvent::Open{path,options} if path.contains("图像") && options.hdu==Some(2)));
        let root=window.root.clone();drop(window);fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn withdrawal_and_claim_cannot_both_win() {
        let root = std::env::temp_dir().join(format!("fv-claim-{}", uuid::Uuid::new_v4()));
        let window = Instance::new(root.clone()).unwrap();
        let open = || WindowEvent::Open { path: "fixture.fits".into(), options: Default::default() };

        let (request, _) = Instance::send(&window.path, open()).unwrap();
        assert!(!finish_forward(&request, Instant::now()));
        assert!(fs::rename(&request, request.with_extension("claimed")).is_err());
        assert!(window.poll(false).is_empty());

        let (request, _) = Instance::send(&window.path, open()).unwrap();
        fs::rename(&request, request.with_extension("claimed")).unwrap();
        assert!(finish_forward(&request, Instant::now()));
        assert!(request.with_extension("claimed").is_file());

        drop(window);
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn expired_and_legacy_open_requests_are_never_dispatched() {
        let root = std::env::temp_dir().join(format!("fv-open-{}", uuid::Uuid::new_v4()));
        let window = Instance::new(root.clone()).unwrap();
        for (schema, deadline_ms) in [(CLAIMED_OPEN_SCHEMA, now()), (1, now() + REQUEST_MS)] {
            let request = window.path.join(format!("{}.request", uuid::Uuid::new_v4().simple()));
            let event = WindowEvent::Open { path: "fixture.fits".into(), options: Default::default() };
            write_new(&request, &Command { schema, deadline_ms, event }).unwrap();
            assert!(window.poll(false).is_empty());
            assert!(!request.with_extension("ack").exists());
        }
        drop(window);
        fs::remove_dir(root).unwrap();
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn stale_reaping_requires_a_dead_owner_and_preserves_unrelated_entries() {
        let root = std::env::temp_dir().join(format!("fv-reap-{}", uuid::Uuid::new_v4()));
        let window = Instance::new(root.clone()).unwrap();
        let mut state: State = read(&window.path.join("state.json")).unwrap();
        state.heartbeat = now().saturating_sub(REAP_HEARTBEAT_MS + 1);
        replace_state(&window.path.join("state.json"), &state).unwrap();

        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--list").stdout(std::process::Stdio::null()).spawn().unwrap();
        state.pid = Some(child.id());
        assert!(child.wait().unwrap().success());
        drop(child);
        let dead = root.join(uuid::Uuid::new_v4().simple().to_string());
        let unrelated = root.join(uuid::Uuid::new_v4().simple().to_string());
        let legacy = root.join(uuid::Uuid::new_v4().simple().to_string());
        for directory in [&dead, &unrelated, &legacy] {
            fs::create_dir(directory).unwrap();
        }
        replace_state(&dead.join("state.json"), &state).unwrap();
        replace_state(&unrelated.join("state.json"), &state).unwrap();
        fs::write(unrelated.join("keep.txt"), b"keep").unwrap();
        replace_state(&legacy.join("state.json"), &serde_json::json!({
            "schema":1,"heartbeat":state.heartbeat,"focused":0,"local_files":true
        })).unwrap();

        let reaping_supported = owner_exited(&state);
        assert!(Instance::targets(&root).is_empty());
        assert!(window.path.is_dir());
        assert_eq!(dead.is_dir(), !reaping_supported);
        assert_eq!(fs::read(unrelated.join("keep.txt")).unwrap(), b"keep");
        assert!(unrelated.join("state.json").is_file());
        assert!(legacy.join("state.json").is_file());
        drop(window);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]fn remote_helpers_can_exit_but_never_accept_a_local_file_forward(){
        let root=std::env::temp_dir().join(format!("fv-windows-{}",uuid::Uuid::new_v4()));let remote=Instance::remote(root.clone()).unwrap();
        let source=root.join("local.fits");fs::write(&source,b"fixture").unwrap();assert!(!Instance::forward(&root,source.to_string_lossy().into_owned(),Default::default()));
        let local=Instance::new(root.clone()).unwrap();local.exit_all().unwrap();assert!(matches!(remote.poll(false).as_slice(),[WindowEvent::Exit]));
        drop(local);drop(remote);fs::remove_dir_all(root).unwrap();
    }
}
