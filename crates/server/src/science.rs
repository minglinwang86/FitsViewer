//! Per-host scientific worker, document leases and explicitly pinned result files.
//! 宿主独占科研子进程树和已交付产物；文档引用独立于 PRO 面板生命周期。
use serde_json::{json,Value};
use std::{collections::{HashMap,HashSet,VecDeque},io::{BufRead,BufReader,Read,Write},path::{Path,PathBuf},process::{Child,Command,Stdio},sync::{mpsc,Arc,Mutex,Weak,atomic::{AtomicBool,Ordering}},time::{Duration,Instant}};
use crate::{science_process,science_sessions::{Sessions,Role,Release,bind_job_params}};
type OwnedChild=Arc<Mutex<Child>>;
type OwnedTree=Arc<Mutex<science_process::Tree>>;
type WorkerKey=Weak<Mutex<Child>>;
type PipeResult<T>=Result<T,String>;
struct Request {bytes:Vec<u8>,written:mpsc::Sender<PipeResult<()>>}
struct Process {child:OwnedChild,tree:OwnedTree,input:mpsc::Sender<Request>,output:mpsc::Receiver<PipeResult<String>>,_owner:science_process::SpawnOwner}
const SCIENCE_DEADLINE:Duration=Duration::from_secs(120);
const MAX_JOB_TICKETS:usize=256;
struct JobTicket {id:String,worker:WorkerKey,tags:Value,delivered:bool}
fn job_tags(params:&Value)->Value {
    let mut tags=json!({});
    for key in ["_viewer_session","_document_generation","_science_role","_role_epoch","_gaia_generation"] {
        if let Some(value)=params.get(key) {tags[key]=value.clone();}
    }
    tags
}
impl JobTicket {
    fn matches(&self,params:&Value)->bool {
        let tags=job_tags(params);
        tags==self.tags || tags==json!({}) && self.tags.as_object().is_some_and(|tags|
            tags.len()==1 && tags.contains_key("_science_role"))
    }
}
struct BridgePeer {seen:Instant,online:bool}
struct Bus {sequence:u64,events:VecDeque<Value>,bridges:HashMap<String,BridgePeer>}
struct Artifact {path:PathBuf,owner:String,group:String,epoch:u64,document:u64,pins:HashSet<String>,created:Instant}
#[cfg(feature="pro")]
struct ActiveSave {owner:String,document:u64,epoch:u64,cancel:Arc<crate::download_save::SaveControl>}
#[cfg(feature="pro")]
struct SaveGuard<'a>(&'a Mutex<Option<ActiveSave>>);
#[cfg(feature="pro")]
impl Drop for SaveGuard<'_>{fn drop(&mut self){if let Ok(mut save)=self.0.lock(){save.take();}}}
pub struct Bridge {
    python:Mutex<PathBuf>,environment_config:PathBuf,script:PathBuf,cache:PathBuf,instance:String,
    serial:Mutex<()>,process:Mutex<Option<Process>>,child:Mutex<Option<(OwnedChild,OwnedTree)>>,
    sessions:Mutex<Sessions>,artifacts:Mutex<HashMap<String,Artifact>>,bus:Mutex<Bus>,jobs:Mutex<VecDeque<JobTicket>>,stopping:AtomicBool,stop_pending:AtomicBool,
    #[cfg(feature="pro")]
    active_save:Mutex<Option<ActiveSave>>,
    #[cfg(all(test,feature="pro"))]
    save_checkpoint:Mutex<Option<Arc<crate::download_save::TestCheckpoint>>>,
}
impl Bridge {
    pub fn new(python:Option<PathBuf>,project:&Path,cache:PathBuf)->Self {
        let linked=if cfg!(windows){std::env::var_os("LOCALAPPDATA").map(PathBuf::from).and_then(|p|std::fs::read(p.join("FitsViewer/environment.json")).ok()).and_then(|b|serde_json::from_slice::<Value>(&b).ok()).and_then(|v|v["python"].as_str().map(PathBuf::from)).filter(|p|p.is_file())}else{None};
        let environment_config=cache.join("environment.json");
        let configured_python=|key:&str|std::env::var_os(key).filter(|path|!path.is_empty()).map(PathBuf::from);
        let python=python
            .or_else(||configured_python("FITSVIEWER_PYTHON"))
            .or_else(||crate::environment::selected(&environment_config))
            .or_else(||configured_python("FITSVIEWER_DEFAULT_PYTHON"))
            .or(linked)
            .unwrap_or_else(||PathBuf::from(if cfg!(windows){"python"}else{"python3"}));
        let instance=format!("host-{}-{}",std::process::id(),uuid::Uuid::new_v4().simple());
        Self{python:Mutex::new(python),environment_config,script:project.join("web/python/fitsviewer_science.py"),cache:cache.join(&instance),instance,serial:Mutex::new(()),process:Mutex::new(None),child:Mutex::new(None),sessions:Mutex::new(Sessions::default()),artifacts:Mutex::new(HashMap::new()),bus:Mutex::new(Bus{sequence:0,events:VecDeque::new(),bridges:HashMap::new()}),jobs:Mutex::new(VecDeque::new()),stopping:AtomicBool::new(false),stop_pending:AtomicBool::new(false),#[cfg(feature="pro")] active_save:Mutex::new(None),#[cfg(all(test,feature="pro"))] save_checkpoint:Mutex::new(None)}
    }
    pub fn cache_root(&self)->&Path{&self.cache}
    pub fn ensure_cache(&self)->Result<(),String>{std::fs::create_dir_all(&self.cache).map_err(|e|e.to_string())?;std::fs::write(self.cache.join(".owner"),&self.instance).map_err(|e|e.to_string())}
    pub fn start_reaper(this:&Arc<Self>){
        let weak=Arc::downgrade(this);
        std::thread::spawn(move||loop{
            std::thread::sleep(Duration::from_secs(2));
            let Some(bridge)=weak.upgrade()else{break;};if bridge.stopping.load(Ordering::Acquire){break;}
            if let Ok(_guard)=bridge.serial.try_lock(){bridge.reap_locked();};
        });
    }
    fn start(&self)->Result<Process,String>{
        if self.stopping.load(Ordering::Acquire){return Err("Scientific host has stopped".into());}
        if !self.script.is_file(){return Err("The scientific adapter is missing from this installation".into());}
        self.ensure_cache()?;
        let log=std::fs::OpenOptions::new().create(true).append(true).open(self.cache.join("worker.log")).map_err(|e|e.to_string())?;
        let mut command=Command::new(self.python.lock().map_err(|_|"Python selection lock failed")?.clone());
        command.arg("-u").arg(&self.script).arg("--cache").arg(&self.cache).env("PYTHONIOENCODING","utf-8").env("MPLBACKEND","Agg").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(log);
        if let Ok(binary)=std::env::current_exe(){command.env("FITSVIEWER_CORE_BINARY",binary);}
        let (mut child,mut owned_tree,owner)=science_process::spawn(command).map_err(|e|format!("Cannot start selected Python environment: {e}. Configure --python or FITSVIEWER_PYTHON."))?;
        let (Some(mut stdin),Some(stdout))=(child.stdin.take(),child.stdout.take())else{owned_tree.stop();let _=child.kill();let _=child.wait();return Err("Missing scientific worker pipes".into());};
        let tree=Arc::new(Mutex::new(owned_tree));
        let (input,requests)=mpsc::channel::<Request>();
        std::thread::spawn(move||{
            for request in requests {
                let result=stdin.write_all(&request.bytes).and_then(|_|stdin.flush()).map_err(|error|error.to_string());
                let failed=result.is_err();
                if request.written.send(result).is_err() || failed {break;}
            }
        });
        let (sender,output)=mpsc::sync_channel(2);
        std::thread::spawn(move||{
            let mut reader=BufReader::new(stdout);
            loop{
                let mut bytes=Vec::new();
                match reader.by_ref().take(32*1024*1024+1).read_until(b'\n',&mut bytes){
                    Ok(0)=>break,
                    Ok(_) if bytes.len()>32*1024*1024=>{let _=sender.send(Err("Scientific response exceeds 32 MiB".into()));break;},
                    Ok(_)=>{let line=String::from_utf8(bytes).map_err(|e|e.to_string());if sender.send(line).is_err(){break;}},
                    Err(error)=>{let _=sender.send(Err(error.to_string()));break;},
                }
            }
        });
        let child=Arc::new(Mutex::new(child));*self.child.lock().unwrap()=Some((child.clone(),tree.clone()));let process=Process{child,tree,input,output,_owner:owner};
        if self.stopping.load(Ordering::Acquire){self.retire(process);return Err("Scientific host stopped while the worker was starting".into());}Ok(process)
    }
    fn exchange(&self,operation:&str,params:&Value,start:bool)->Result<Option<(Value,WorkerKey)>,String>{
        let mut encoded=serde_json::to_vec(&json!({"id":1,"operation":operation,"params":params})).map_err(|e|e.to_string())?;
        if encoded.len()>8*1024*1024{return Err("Scientific request exceeds 8 MiB".into());}
        encoded.push(b'\n');
        let mut slot=self.process.lock().map_err(|_|"Scientific worker lock failed")?;
        if slot.is_none() && start {*slot=Some(self.start()?);}
        let Some(process)=slot.as_ref() else {return Ok(None);};
        let result=exchange_pipes(&process.input,&process.output,encoded,SCIENCE_DEADLINE);
        match result {
            Ok(response)=>Ok(Some((response,Arc::downgrade(&process.child)))),
            Err(error)=>{
                let process=slot.take().unwrap();
                drop(slot);
                self.retire(process);
                Err(error)
            }
        }
    }
    fn retire(&self,process:Process){
        let mut child=self.child.lock().unwrap();
        if child.as_ref().is_some_and(|(active,_)|Arc::ptr_eq(active,&process.child)){child.take();}
        drop(child);
        // A blocked pipe can only be released by ending the process tree. Never
        // write shutdown to that pipe, or wait for the tree under the bridge locks.
        std::thread::spawn(move||stop(process,false));
    }
    fn result(response:Value)->Result<Value,String>{if response["ok"]==true{Ok(response["result"].clone())}else{Err(response["error"].as_str().unwrap_or("Scientific operation failed").into())}}
    fn apply_releases(&self,releases:Vec<Release>)->Result<(),String>{
        if releases.is_empty(){return Ok(());}
        let mut failure=None;
        for release in releases {
            let operation=if release.role==Role::View{if release.close_view{"release_owner"}else{"release_document"}}else if release.role==Role::Gaia{"release_gaia_owner"}else{"release_pro_owner"};
            let mut params=json!({"_viewer_session":release.owner,"_science_role":if release.role==Role::Gaia{"gaia"}else if release.role==Role::Pro{"pro"}else{"view"}});
            if let Some(document)=release.document{params["_document_generation"]=document.into();}
            if let Some(epoch)=release.epoch{params["_role_epoch"]=epoch.into();}
            let result=self.exchange(operation,&params,false).and_then(|response|match response{
                Some((response,_))=>Self::result(response).map(|_|()),
                None=>Ok(()),
            });
            if let Err(error)=result{
                failure=Some(error);
                let process=self.process.lock().unwrap().take();
                if let Some(process)=process{self.retire(process);}
            }
            let mut artifacts=self.artifacts.lock().unwrap();
            artifacts.retain(|_,artifact|{
                if release.close_view{artifact.pins.remove(&release.owner);}
                let matches=artifact.owner==release.owner && match release.role {
                    Role::View=>release.document.is_none_or(|generation|artifact.document<=generation),
                    Role::Pro=>artifact.group=="pro" && release.epoch.is_none_or(|epoch|artifact.epoch<=epoch),
                    Role::Gaia=>artifact.group=="gaia" && release.epoch.is_none_or(|epoch|artifact.epoch<=epoch),
                };
                if matches && artifact.pins.is_empty(){let _=std::fs::remove_file(&artifact.path);false}else{artifact.path.is_file()}
            });
        }
        failure.map_or(Ok(()),|error|Err(format!("Scientific session cleanup failed; worker stopped: {error}")))
    }
    fn reap_locked(&self){
        let releases=self.sessions.lock().unwrap().expire();let expired=!releases.is_empty();if let Err(error)=self.apply_releases(releases){eprintln!("{error}");}
        if expired{self.stop_pending.store(true,Ordering::Release);}
        self.stop_if_idle();
        self.artifacts.lock().unwrap().retain(|_,artifact|{
            if artifact.pins.is_empty() && artifact.created.elapsed()>Duration::from_secs(15){let _=std::fs::remove_file(&artifact.path);false}else{artifact.path.is_file()}
        });
    }
    fn stop_if_idle(&self){
        if !self.stop_pending.load(Ordering::Acquire) || self.sessions.lock().unwrap().scientific_roles(){return;}
        // Base-mode dependency tasks also own the worker; another window closing
        // a PRO/document lease must not terminate their pip process mid-install.
        // 极简依赖任务也持有 worker；其他窗口关闭不能中断正在运行的安装。
        let busy=self.exchange("environment_busy",&json!({}),false).ok().flatten()
            .and_then(|(response,_)|Self::result(response).ok())
            .is_some_and(|value|value["active_jobs"].as_u64().unwrap_or(0)>0 || value["pending_results"].as_u64().unwrap_or(0)>0);
        if !busy{self.stop_pending.store(false,Ordering::Release);self.stop_worker();}
    }
    pub fn call(&self,operation:&str,mut params:Value)->Result<Value,String>{
        if ["artifact_detach","release_owner","release_pro_owner","release_gaia_owner"].contains(&operation){return Err("Internal scientific lifecycle operation".into());}
        #[cfg(not(feature="pro"))] crate::mini_science(operation,&params)?;
        bind_job_params(operation,&mut params)?;
        #[cfg(feature="pro")]
        let early_release={
            // A save owns the serial lock, so cancellation must signal it before
            // waiting for that lock. Other scientific requests stay serialized.
            // 保存期间占有串行锁；取消/释放先发中断，不能在锁后排队等复制结束。
            if operation=="persist_cancel"{return self.cancel_save(&params);}
            if ["release_view","release_document","release_pro"].contains(&operation){
                // Tombstone first, then signal: a save between prepare and active
                // registration must also observe the close instead of starting.
                let release=self.sessions.lock().map_err(|_|"Session lock failed")?.prepare(operation,&params)?;
                self.release_save(operation,&params)?;Some(release)
            }else{None}
        };
        let _guard=self.serial.lock().map_err(|_|"Scientific session lock failed")?;
        if self.stopping.load(Ordering::Acquire){return Err("Scientific host has stopped".into());}
        self.reap_locked();
        if operation.starts_with("environment_") && operation!="environment_busy" {
            if operation=="environment_candidates"{return Ok(crate::environment::candidates(&self.python.lock().unwrap()));}
            if !["environment_info","environment_select"].contains(&operation){return Err("Unknown environment action".into());}
            let busy=if let Some((response,_))=self.exchange("environment_busy",&json!({}),false)?{Self::result(response)?}else{json!({"active_jobs":0,"installing":false})};
            let active=busy["active_jobs"].as_u64().unwrap_or(0);
            let pending=busy["pending_results"].as_u64().unwrap_or(0);
            if operation=="environment_select" {
                if active>0 || pending>0{return Err(format!("Cannot switch Python while {active} scientific/dependency tasks are active and {pending} results await delivery; finish or cancel them and collect their results first"));}
                let candidate=PathBuf::from(params["python"].as_str().ok_or("Select an existing Python interpreter")?);
                if !candidate.is_absolute() || !candidate.is_file(){return Err("Select an absolute path to an existing Python interpreter".into());}
                let mut value=crate::environment::probe(&candidate)?;
                let resolved=PathBuf::from(value["executable"].as_str().ok_or("Python executable unavailable")?);
                crate::environment::save(&self.environment_config,&resolved)?;
                self.stop_worker();
                *self.python.lock().unwrap()=resolved;
                value["active_jobs"]=0.into();value["can_switch"]=true.into();value["selected"]=true.into();return Ok(value);
            }
            let mut value=crate::environment::probe(&self.python.lock().unwrap())?;
            value["active_jobs"]=active.into();value["pending_results"]=pending.into();value["installing"]=busy["installing"].clone();value["can_switch"]=(active==0 && pending==0).into();return Ok(value);
        }
        if operation=="runtime_status"{
            let pid=self.child.lock().unwrap().as_ref().and_then(|(child,_)|child.lock().ok().and_then(|mut c|if c.try_wait().ok().flatten().is_none(){Some(c.id())}else{None}));
            let artifacts=self.artifacts.lock().unwrap();let (views,pro,gaia)=self.sessions.lock().unwrap().counts();
            return Ok(json!({"worker_running":pid.is_some(),"worker_pid":pid,"view_sessions":views,"pro_sessions":pro,"gaia_sessions":gaia,"artifacts":artifacts.len(),"artifact_bytes":artifacts.values().filter_map(|a|a.path.metadata().ok()).map(|m|m.len()).sum::<u64>()}));
        }
        #[cfg(feature="pro")]
        let (owner,releases)=if let Some(release)=early_release{release}else{self.sessions.lock().unwrap().prepare(operation,&params)?};
        #[cfg(not(feature="pro"))]
        let (owner,releases)=self.sessions.lock().unwrap().prepare(operation,&params)?;
        if operation=="release_document"{if let Some(paths)=params["preserve_paths"].as_array(){self.pin_paths(&owner,paths,false)?;}}
        self.apply_releases(releases)?;
        if ["release_view","release_pro","gaia_release","release_document"].contains(&operation){
            self.stop_pending.store(true,Ordering::Release);self.stop_if_idle();
            return Ok(json!({"released":true}));
        }
        if ["pro_acquire","pro_heartbeat","gaia_acquire","gaia_heartbeat","view_heartbeat"].contains(&operation){return Ok(json!({"acquired":true}));}
        if operation=="artifact_refs"{self.pin_paths(&owner,params["paths"].as_array().ok_or("Artifact references require paths")?,true)?;return Ok(json!({"updated":true}));}
        #[cfg(feature="pro")]
        if operation=="persist_download"{return self.persist_download(&params,&owner);}
        #[cfg(feature="pro")]
        if operation.starts_with("bridge_") || operation=="samp_bridge"{return self.bridge_command(operation,&params,&owner);}
        let polling=["job_cancel","job_status"].contains(&operation);
        let job=if polling{Some(params["job_id"].as_str().ok_or("Scientific job ID is required")?)}else{None};
        let mut known=false;
        if let Some(id)=job {
            let jobs=self.jobs.lock().unwrap();
            if let Some(ticket)=jobs.iter().find(|ticket|ticket.id==id){
                if !ticket.matches(&params){return Err("Job belongs to a different document or scientific role lease".into());}
                known=true;
                let current=self.process.lock().unwrap().as_ref().is_some_and(|process|ticket.worker.ptr_eq(&Arc::downgrade(&process.child)));
                if !current{return Ok(worker_lost(ticket.delivered));}
            }
        }
        let (response,worker)=match self.exchange(operation,&params,!polling){
            Ok(Some(exchange))=>exchange,
            Ok(None)=>return Ok(worker_lost(false)),
            Err(_) if known=>return Ok(worker_lost(false)),
            Err(error)=>return Err(error),
        };
        if polling && response["error_category"]=="job_unavailable"{
            return Ok(if known{json!({"state":"consumed","reason":"history_limit","cancel_requested":false})}
                else{json!({"state":"failed","error_category":"job_unavailable","error":"Job is unavailable","cancel_requested":false})});
        }
        let mut result=Self::result(response)?;let mut detached=vec![];
        self.register_artifacts(&mut result,&owner,&params,&mut detached)?;
        if !detached.is_empty(){
            let transferred=self.exchange("artifact_detach",&json!({"artifact_ids":detached}),false).ok().flatten()
                .is_some_and(|(response,_)|Self::result(response).is_ok());
            if !transferred{return Err("Failed to transfer scientific artifacts to the host".into());}
        }
        if operation=="job_start" {
            if let Some(id)=result["job_id"].as_str() {
                let mut jobs=self.jobs.lock().unwrap();
                jobs.push_back(JobTicket{id:id.into(),worker,tags:job_tags(&params),delivered:false});
                if jobs.len()>MAX_JOB_TICKETS{jobs.pop_front();}
            }
        }
        if operation=="job_status" && matches!(result["state"].as_str(),Some("completed"|"failed"|"cancelled"|"consumed")){
            if let Some(ticket)=self.jobs.lock().unwrap().iter_mut().find(|ticket|Some(ticket.id.as_str())==job){ticket.delivered=true;}
        }
        Ok(result)
    }
    #[cfg(feature="pro")]
    fn cancel_save(&self,params:&Value)->Result<Value,String>{
        if params["_file_capability"]==true || params["_science_role"]!="pro"{return Err("Save cancellation requires the current PRO role".into());}
        let owner=params["_viewer_session"].as_str().filter(|owner|!owner.is_empty() && owner.len()<=128).ok_or("Save cancellation requires a viewer session")?;
        let document=params["_document_generation"].as_u64().ok_or("Save cancellation requires a document generation")?;
        let epoch=params["_role_epoch"].as_u64().ok_or("Save cancellation requires a PRO role epoch")?;
        if !self.sessions.lock().map_err(|_|"Session lock failed")?.active_pro(owner,document,epoch){return Err("Save cancellation belongs to a released document or role".into());}
        let save=self.active_save.lock().map_err(|_|"Save state lock failed")?;
        let requested=save.as_ref().is_some_and(|save|{
            let matches=save.owner==owner && save.document==document && save.epoch==epoch;
            matches && save.cancel.request_cancel()
        });
        Ok(json!({"cancel_requested":requested,"reason":if requested{"Save cancellation requested"}else{"Save already completed or has not started"}}))
    }
    #[cfg(feature="pro")]
    fn release_save(&self,operation:&str,params:&Value)->Result<(),String>{
        let owner=params["_viewer_session"].as_str().unwrap_or("cli");
        if owner.is_empty() || owner.len()>128{return Err("Invalid viewer session".into());}
        if operation=="release_pro" && Role::of(operation,params)!=Role::Pro{return Ok(());}
        let save=self.active_save.lock().map_err(|_|"Save state lock failed")?;
        if let Some(save)=save.as_ref(){
            let matches=save.owner==owner && if operation=="release_pro"{
                params["_role_epoch"].as_u64().is_none_or(|epoch|save.epoch<=epoch)
            }else{params["_document_generation"].as_u64().is_none_or(|document|save.document<=document)};
            if matches{save.cancel.request_cancel();}
        }Ok(())
    }
    #[cfg(feature="pro")]
    fn persist_download(&self,params:&Value,owner:&str)->Result<Value,String>{
        if params["_file_capability"]==true{return Err("File-only remote sessions cannot save downloads beside a source".into());}
        let document=params["_document_generation"].as_u64().ok_or("Save requires a current document generation")?;
        let epoch=params["_role_epoch"].as_u64().ok_or("Save requires a current PRO role epoch")?;
        if params["_science_role"]!="pro"{return Err("Save requires the PRO role".into());}
        let id=params["artifact_id"].as_str().ok_or("Choose an owned FITS artifact")?;
        let artifacts=self.artifacts.lock().map_err(|_|"Artifact lock failed")?;
        let artifact=artifacts.get(id).ok_or("Download artifact expired")?;
        if artifact.owner!=owner || artifact.group!="pro" || artifact.document!=document || artifact.epoch!=epoch{return Err("Download artifact does not belong to the current document and PRO role".into());}
        let path=artifact.path.clone();drop(artifacts);
        let source=params["source_path"].as_str().unwrap_or("");
        let cancel=crate::download_save::SaveControl::new(self.stopping.load(Ordering::Acquire));
        #[cfg(test)] let cancel=cancel.with_checkpoint(self.save_checkpoint.lock().unwrap().clone());
        let cancel=Arc::new(cancel);
        *self.active_save.lock().map_err(|_|"Save state lock failed")?=Some(ActiveSave{owner:owner.into(),document,epoch,cancel:cancel.clone()});
        let _save_guard=SaveGuard(&self.active_save);
        if !self.sessions.lock().map_err(|_|"Session lock failed")?.active_pro(owner,document,epoch){return Err("Download save belongs to a released document or role".into());}
        let result=crate::download_save::save(&path,Path::new(source),&self.cache,&cancel)?;
        Ok(match result{
            crate::download_save::Saved::File(path)=>json!({"status":"saved","saved_path":path,"path":path,"artifact_id":id,"persistent":true,"kind":"fits","source_path":source}),
            crate::download_save::Saved::ArtifactOnly(reason)=>json!({"status":"artifact_only","path":format!("artifact:{id}"),"artifact_id":id,"persistent":false,"kind":"fits","reason":reason}),
        })
    }
    fn register_artifacts(&self,value:&mut Value,owner:&str,params:&Value,detached:&mut Vec<String>)->Result<(),String>{
        match value{
            Value::Object(object)=>{
                if let Some(path)=object.remove("_path").and_then(|v|v.as_str().map(PathBuf::from)){
                    let id=object.get("artifact_id").and_then(Value::as_str).ok_or("Invalid session artifact")?.to_owned();
                    let path=match path.canonicalize(){Ok(path)=>path,Err(_) if !self.artifacts.lock().unwrap().contains_key(&id)=>{object.insert("artifact_available".into(),false.into());object.insert("artifact_id".into(),Value::Null);object.insert("artifact_error".into(),"Temporary result expired; run the task again".into());return Ok(());},Err(error)=>return Err(error.to_string())};let root=self.cache.canonicalize().map_err(|e|e.to_string())?;
                    if !path.starts_with(root) || !path.is_file(){return Err("Artifact is outside the host cache".into());}
                    let mut artifacts=self.artifacts.lock().unwrap();artifacts.retain(|_,a|a.path.is_file());
                    if !artifacts.contains_key(&id){
                        if artifacts.len()>=64 || artifacts.values().filter_map(|a|a.path.metadata().ok()).map(|m|m.len()).sum::<u64>()+path.metadata().map_err(|e|e.to_string())?.len()>512*1024*1024{let _=std::fs::remove_file(&path);return Err("Session export cache is full; close unused views".into());}
                        artifacts.insert(id.clone(),Artifact{path,owner:owner.into(),group:object.get("artifact_group").and_then(Value::as_str).unwrap_or("pro").into(),epoch:object.get("role_epoch").and_then(Value::as_u64).or(params["_role_epoch"].as_u64()).unwrap_or(0),document:object.get("document_generation").and_then(Value::as_u64).or(params["_document_generation"].as_u64()).unwrap_or(0),pins:HashSet::new(),created:Instant::now()});
                    }
                    detached.push(id);
                }
                for child in object.values_mut(){self.register_artifacts(child,owner,params,detached)?;}
            },Value::Array(array)=>for child in array{self.register_artifacts(child,owner,params,detached)?;},_=>{},
        }Ok(())
    }
    fn pin_paths(&self,owner:&str,paths:&[Value],replace:bool)->Result<(),String>{
        if paths.len()>128 || paths.iter().any(|p|p.as_str().is_none_or(|p|p.len()>32768)){return Err("Invalid artifact references".into());}
        let mut artifacts=self.artifacts.lock().unwrap();
        for (id,artifact) in &mut *artifacts{
            if replace{artifact.pins.remove(owner);}
            if paths.iter().filter_map(Value::as_str).any(|p|p.strip_prefix("artifact:")==Some(id.as_str()) || Path::new(p).canonicalize().is_ok_and(|p|p==artifact.path)){artifact.pins.insert(owner.into());}
        }Ok(())
    }
    #[cfg(feature="pro")]
    fn bridge_command(&self,operation:&str,params:&Value,owner:&str)->Result<Value,String>{
        let mut bus=self.bus.lock().unwrap();
        let action=if operation=="samp_bridge"{params["action"].as_str().unwrap_or("status")}else{operation.strip_prefix("bridge_").unwrap_or("")};
        bus.bridges.retain(|_,peer|peer.seen.elapsed()<Duration::from_secs(300));
        if action=="start" && operation=="bridge_start" {
            if bus.bridges.len()>=128 && !bus.bridges.contains_key(owner){return Err("Too many SAMP bridges".into());}
            // Publish online status only after the CLI has connected to its Hub.
            bus.bridges.insert(owner.to_owned(),BridgePeer{seen:Instant::now(),online:false});
            return Ok(json!({"connected":false}));
        }
        if action=="stop" && operation=="bridge_stop" {
            bus.bridges.remove(owner);
            return Ok(json!({"connected":false}));
        }
        if action=="disconnect" {
            bus.bridges.clear();
            bus.events.clear();
            return Ok(json!({"connected":false}));
        }
        // Only start can register a bridge. A disconnected instance gets a stop
        // command on its next control request, even after a new bridge starts.
        if ["heartbeat","poll","publish"].contains(&action) {
            let Some(peer)=bus.bridges.get_mut(owner) else {
                return Ok(json!({"connected":false,"command":"disconnect"}));
            };
            peer.seen=Instant::now();
            peer.online=true;
            if action=="heartbeat"{return Ok(json!({"connected":true}));}
        }
        if action=="status" || action=="connect"{return Ok(json!({"connected":bus.bridges.values().any(|peer|peer.online && peer.seen.elapsed()<Duration::from_secs(15)),"transport":"local bridge over existing forwarded HTTP","hint":"Run fitsviewer samp-bridge --url <forwarded viewer URL> on the machine running TOPCAT/Aladin."}));}
        if action=="poll" || action=="events"{
            let after=params["after"].as_u64().unwrap_or(0);let direction=if action=="poll"{"to_hub"}else{"from_hub"};
            return Ok(json!({"events":bus.events.iter().filter(|e|e["sequence"].as_u64().unwrap_or(0)>after && e["direction"]==direction).collect::<Vec<_>>(),"latest":bus.sequence}));
        }
        if action=="send" || action=="publish"{
            if params.to_string().len()>1024*1024{return Err("SAMP message exceeds 1 MiB".into());}
            let mtype=params["mtype"].as_str().ok_or("Missing SAMP mtype")?;
            if !["image.load.fits","table.load.votable","table.load.fits","coord.pointAt.sky","table.highlight.row","table.select.rowList","spectrum.load.ssa-generic"].contains(&mtype){return Err("Unsupported SAMP mtype".into());}
            bus.sequence+=1;let event=json!({"sequence":bus.sequence,"direction":if action=="send"{"to_hub"}else{"from_hub"},"mtype":mtype,"params":params["params"],"path":params["path"],"recipient":params["recipient"]});
            bus.events.push_back(event);while bus.events.len()>128{bus.events.pop_front();}
            return Ok(json!({"sent":true,"sequence":bus.sequence}));
        }
        Err("Bridge action must be status, send, events or connect".into())
    }
    #[cfg(feature="pro")]
    pub fn import(&self,bytes:&[u8],suffix:&str,owner:&str)->Result<Value,String>{
        let _guard=self.serial.lock().map_err(|_|"Scientific session lock failed")?;
        if self.stopping.load(Ordering::Acquire){return Err("Scientific host has stopped".into());}
        if bytes.len()>64*1024*1024{return Err("Bridge upload exceeds 64 MiB".into());}
        self.sessions.lock().unwrap().prepare_upload(owner)?;
        let suffix=if [".fits",".fit",".fts",".fz",".gz",".vot",".xml",".csv",".dat",".txt"].contains(&suffix){suffix}else{".fits"};
        self.ensure_cache()?;let id=uuid::Uuid::new_v4().simple().to_string();let path=self.cache.join(format!("upload-{id}{suffix}"));std::fs::write(&path,bytes).map_err(|e|e.to_string())?;
        let mut value=json!({"artifact_id":id,"_path":path,"kind":"upload","bytes":bytes.len(),"path":format!("artifact:{id}")});self.register_artifacts(&mut value,owner,&Value::Null,&mut vec![])?;self.pin_paths(owner,&[json!(format!("artifact:{id}"))],false)?;Ok(value)
    }
    pub fn artifact(&self,id:&str)->Result<PathBuf,String>{self.artifacts.lock().unwrap().get(id).map(|a|a.path.clone()).filter(|p|p.is_file()).ok_or_else(||"Session artifact is unavailable".into())}
    /// Capability registration trusts the owned artifact map, never arbitrary result fields.
    /// 仅核实宿主实际登记的所有者，不能信任星表等结果里同名字段。
    pub fn artifact_owned(&self,id:&str,owner:&str)->bool{self.artifacts.lock().is_ok_and(|artifacts|artifacts.get(id).is_some_and(|artifact|artifact.owner==owner && artifact.path.is_file()))}
    pub fn claim(&self,id:&str,owner:&str,generation:Option<u64>)->Result<(),String>{let _guard=self.serial.lock().map_err(|_|"Scientific session lock failed")?;if self.stopping.load(Ordering::Acquire){return Err("Scientific host has stopped".into());}let mut params=json!({"_viewer_session":owner});if let Some(generation)=generation{params["_document_generation"]=generation.into();}self.sessions.lock().unwrap().prepare("artifact_refs",&params)?;self.pin_paths(owner,&[json!(format!("artifact:{id}"))],false)}
    fn stop_worker(&self){
        let process=self.process.try_lock().ok().and_then(|mut slot|slot.take());
        let owned=self.child.lock().ok().and_then(|mut child|child.take());
        if let Some(process)=process{stop(process,true);}
        else if let Some((child,tree))=owned{terminate(&child,&tree);}
        self.cleanup_unregistered();
    }
    fn cleanup_unregistered(&self){
        if self.process.lock().is_ok_and(|slot|slot.is_some()){return;}
        if std::fs::read_to_string(self.cache.join(".owner")).ok().as_deref()!=Some(&self.instance){return;}
        let artifacts=self.artifacts.lock().unwrap();
        if let Ok(entries)=std::fs::read_dir(&self.cache){for entry in entries.flatten(){let path=entry.path();if path.is_file() && path.file_name().is_some_and(|name|name!=".owner" && name!="worker.log") && !artifacts.values().any(|artifact|path.canonicalize().is_ok_and(|path|artifact.path==path)){let _=std::fs::remove_file(path);}}}
    }
    pub fn shutdown(&self){
        self.stopping.store(true,Ordering::Release);
        #[cfg(feature="pro")]
        if let Ok(save)=self.active_save.lock(){if let Some(save)=save.as_ref(){save.cancel.request_cancel();}}
        self.stop_worker();
        self.artifacts.lock().unwrap().clear();
        // Delete only this host's unique, marked directory, never the shared cache parent.
        if std::fs::read_to_string(self.cache.join(".owner")).ok().as_deref()==Some(&self.instance) && self.cache.file_name().is_some_and(|n|n.to_string_lossy()==self.instance){let _=std::fs::remove_dir_all(&self.cache);}
    }
}
fn exchange_pipes(input:&mpsc::Sender<Request>,output:&mpsc::Receiver<PipeResult<String>>,bytes:Vec<u8>,timeout:Duration)->Result<Value,String>{
    let deadline=Instant::now()+timeout;
    let (written,write_reply)=mpsc::channel();
    input.send(Request{bytes,written}).map_err(|_|"Scientific worker input stopped")?;
    let wait_error=|phase,&error:&mpsc::RecvTimeoutError|match error{
        mpsc::RecvTimeoutError::Timeout=>format!("Scientific worker timed out {phase}"),
        mpsc::RecvTimeoutError::Disconnected=>format!("Scientific worker stopped {phase}"),
    };
    write_reply.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|error|wait_error("writing its request",&error))??;
    let remaining=deadline.checked_duration_since(Instant::now()).ok_or("Scientific worker timed out awaiting its response")?;
    let line=output.recv_timeout(remaining).map_err(|error|wait_error("reading its response",&error))??;
    serde_json::from_str(&line).map_err(|e|format!("Invalid scientific response: {e}"))
}
fn worker_lost(delivered:bool)->Value{
    if delivered{return json!({"state":"consumed","reason":"worker_lost","cancel_requested":false});}
    json!({"state":"failed","error_category":"worker_lost","error":"Scientific worker stopped before delivering the job result","cancel_requested":false})
}
fn stop(process:Process,graceful:bool){
    if graceful{
        let (written,_reply)=mpsc::channel();
        let _=process.input.send(Request{bytes:b"{\"operation\":\"shutdown\"}\n".to_vec(),written});
        for _ in 0..10{
            if process.child.lock().unwrap().try_wait().ok().flatten().is_some(){break;}
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    terminate(&process.child,&process.tree);
}
fn terminate(child:&OwnedChild,tree:&OwnedTree){
    if let Ok(mut tree)=tree.lock(){tree.stop();}
    if let Ok(mut child)=child.lock(){let _=child.kill();let _=child.wait();}
}
impl Drop for Bridge{fn drop(&mut self){self.shutdown();}}

#[cfg(all(test,feature="pro"))]
mod bridge_tests {
    use super::*;

    #[test]
    fn disconnect_revokes_registered_bridges_without_stopping_a_later_instance() {
        let root=std::env::temp_dir().join(format!("fv-samp-{}",uuid::Uuid::new_v4()));
        let bridge=Bridge::new(None,&root,root.join("cache"));
        let call=|operation:&str,owner:&str,params:Value|bridge.bridge_command(operation,&params,owner).unwrap();
        let status=||call("samp_bridge","browser",json!({"action":"status"}))["connected"].clone();

        call("bridge_start","old",json!({}));
        assert_eq!(status(),false);
        call("bridge_heartbeat","old",json!({}));
        assert_eq!(status(),true);
        call("samp_bridge","browser",json!({"action":"send","mtype":"image.load.fits"}));
        call("samp_bridge","browser",json!({"action":"disconnect"}));
        assert_eq!(status(),false);
        for operation in ["bridge_heartbeat","bridge_poll","bridge_publish"] {
            assert_eq!(call(operation,"old",json!({}))["command"],"disconnect");
        }
        assert_eq!(status(),false);
        call("bridge_start","new",json!({}));
        call("bridge_heartbeat","new",json!({}));
        assert_eq!(call("bridge_poll","new",json!({"after":0}))["events"],json!([]));
        call("bridge_stop","old",json!({}));
        assert_eq!(status(),true);
        call("bridge_stop","new",json!({}));
        assert_eq!(status(),false);
    }
}

#[cfg(all(test,feature="pro"))]
mod download_tests {
    use super::*;
    #[test]
    fn download_save_checks_owner_document_role_and_outlives_artifact_release(){
        let root=std::env::temp_dir().join(format!("fv-download-owner-{}",uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();let bridge=Bridge::new(None,&root,root.join("cache"));bridge.ensure_cache().unwrap();
        let mut bytes=vec![b' ';2880];for(index,card)in["SIMPLE  =                    T","BITPIX  =                    8","NAXIS   =                    0","END"].iter().enumerate(){bytes[index*80..index*80+card.len()].copy_from_slice(card.as_bytes());}
        let original=root.join("original.fits");std::fs::write(&original,&bytes).unwrap();let artifact=bridge.cache.join("owned.fits");std::fs::write(&artifact,&bytes).unwrap();
        bridge.artifacts.lock().unwrap().insert("owned".into(),Artifact{path:artifact,owner:"viewer".into(),group:"pro".into(),epoch:2,document:3,pins:HashSet::new(),created:Instant::now()});
        let params=json!({"artifact_id":"owned","source_path":original,"_viewer_session":"viewer","_document_generation":3,"_role_epoch":2,"_science_role":"pro"});
        for(key,value)in[("_document_generation",json!(4)),("_role_epoch",json!(3)),("_science_role",json!("gaia")),("_file_capability",json!(true))]{let mut forged=params.clone();forged[key]=value;assert!(bridge.persist_download(&forged,"viewer").is_err());}
        assert!(bridge.persist_download(&params,"another-viewer").is_err());
        let result=bridge.call("persist_download",params.clone()).unwrap();assert_eq!(result["persistent"],true);let saved=PathBuf::from(result["saved_path"].as_str().unwrap());
        assert!(!bridge.artifacts.lock().unwrap().values().any(|item|item.path==saved));
        bridge.call("release_document",json!({"_viewer_session":"viewer","_document_generation":3})).unwrap();
        assert!(saved.is_file());assert_eq!(std::fs::read(&original).unwrap(),bytes);
        assert!(bridge.call("persist_download",params).is_err());drop(bridge);std::fs::remove_dir_all(root).unwrap();
    }
    fn paused_save(phase:crate::download_save::TestPhase)->(PathBuf,Arc<Bridge>,Value,Vec<u8>,crate::download_save::TestGate){
        let root=std::env::temp_dir().join(format!("fv-save-cancel-{}",uuid::Uuid::new_v4()));std::fs::create_dir_all(&root).unwrap();
        let bridge=Arc::new(Bridge::new(None,&root,root.join("cache")));bridge.ensure_cache().unwrap();
        let(checkpoint,gate)=crate::download_save::TestCheckpoint::new(phase);*bridge.save_checkpoint.lock().unwrap()=Some(checkpoint);
        let mut header=vec![b' ';2880];for(index,card)in["SIMPLE  =                    T","BITPIX  =                   64","NAXIS   =                    2","NAXIS1  =                  512","NAXIS2  =                  512","END"].iter().enumerate(){header[index*80..index*80+card.len()].copy_from_slice(card.as_bytes());}
        let original=root.join("original.fits");std::fs::write(&original,&header).unwrap();let artifact=bridge.cache.join("owned.fits");
        let mut file=std::fs::File::create(&artifact).unwrap();file.write_all(&header).unwrap();let size=2880u64+512*512*8;file.set_len(size.div_ceil(2880)*2880).unwrap();drop(file);
        bridge.artifacts.lock().unwrap().insert("owned".into(),Artifact{path:artifact,owner:"viewer".into(),group:"pro".into(),epoch:2,document:3,pins:HashSet::new(),created:Instant::now()});
        let params=json!({"artifact_id":"owned","source_path":original,"_viewer_session":"viewer","_document_generation":3,"_role_epoch":2,"_science_role":"pro"});
        (root,bridge,params,header,gate)
    }
    #[test]
    fn cancellation_and_releases_before_commit_remove_the_partial_copy(){
        use crate::download_save::TestPhase;
        for phase in [TestPhase::Copying,TestPhase::BeforeCommit]{for operation in ["persist_cancel","release_document","release_pro","release_view"]{
            let(root,bridge,params,header,gate)=paused_save(phase);
            let copy_bridge=bridge.clone();let copy_params=params.clone();let copying=std::thread::spawn(move||copy_bridge.call("persist_download",copy_params));
            gate.reached.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(std::fs::read_dir(&root).unwrap().flatten().any(|entry|entry.file_name().to_string_lossy().ends_with(".part") && entry.metadata().is_ok_and(|metadata|metadata.len()>80)));
            let mut wrong=params.clone();wrong["_role_epoch"]=json!(1);assert!(bridge.call("persist_cancel",wrong).is_err());
            // A late close for an older document must leave this copy alone.
            bridge.release_save("release_document",&json!({"_viewer_session":"viewer","_document_generation":2})).unwrap();
            assert!(!bridge.active_save.lock().unwrap().as_ref().unwrap().cancel.is_cancelled());
            let cancel_bridge=bridge.clone();let cancelling=std::thread::spawn(move||cancel_bridge.call(operation,params));
            assert!(gate.cancel_requests.recv_timeout(Duration::from_secs(10)).unwrap(),"{phase:?}: {operation}");
            gate.resume.send(()).unwrap();
            let cancellation=cancelling.join().unwrap().unwrap();if operation=="persist_cancel"{assert_eq!(cancellation["cancel_requested"],true);}
            assert!(copying.join().unwrap().unwrap_err().contains("cancel"));
            assert!(bridge.active_save.lock().unwrap().is_none());assert_eq!(std::fs::read(root.join("original.fits")).unwrap(),header);
            assert!(!std::fs::read_dir(&root).unwrap().flatten().any(|entry|entry.file_name().to_string_lossy().contains(".part") || entry.file_name().to_string_lossy().starts_with("fitsviewer-download-")));
            bridge.shutdown();drop(bridge);std::fs::remove_dir_all(root).unwrap();
        }}
    }
    #[test]
    fn committed_save_rejects_late_cancel_and_survives_releases_and_user_replacement(){
        for operation in ["persist_cancel","release_document","release_pro","release_view"]{
            let(root,bridge,params,header,gate)=paused_save(crate::download_save::TestPhase::Committed);
            let copy_bridge=bridge.clone();let copy_params=params.clone();let copying=std::thread::spawn(move||copy_bridge.call("persist_download",copy_params));
            gate.reached.recv_timeout(Duration::from_secs(10)).unwrap();
            let saved=std::fs::read_dir(&root).unwrap().flatten().find(|entry|entry.file_name().to_string_lossy().starts_with("fitsviewer-download-")).unwrap().path();
            assert!(saved.metadata().unwrap().len()>1024*1024);
            std::fs::remove_file(&saved).unwrap();std::fs::write(&saved,b"user replacement after commit").unwrap();
            let cancel_bridge=bridge.clone();let cancelling=std::thread::spawn(move||cancel_bridge.call(operation,params));
            assert!(!gate.cancel_requests.recv_timeout(Duration::from_secs(10)).unwrap(),"{operation}");
            gate.resume.send(()).unwrap();
            let cancellation=cancelling.join().unwrap().unwrap();if operation=="persist_cancel"{assert_eq!(cancellation["cancel_requested"],false);}
            let result=copying.join().unwrap().unwrap();assert_eq!(result["status"],"saved");assert_eq!(result["persistent"],true);
            assert_eq!(PathBuf::from(result["saved_path"].as_str().unwrap()),saved.canonicalize().unwrap());
            assert!(bridge.active_save.lock().unwrap().is_none());assert_eq!(std::fs::read(root.join("original.fits")).unwrap(),header);
            assert!(!std::fs::read_dir(&root).unwrap().flatten().any(|entry|entry.file_name().to_string_lossy().ends_with(".part")));
            bridge.shutdown();drop(bridge);assert_eq!(std::fs::read(saved).unwrap(),b"user replacement after commit");std::fs::remove_dir_all(root).unwrap();
        }
    }
}
