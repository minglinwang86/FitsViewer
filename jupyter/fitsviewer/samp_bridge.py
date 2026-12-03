"""Optional local SAMP bridge over an existing SSH-forwarded viewer HTTP endpoint.
本机桥接器复用已有 HTTP/SSH 转发；Astropy 与 Hub 均由用户环境提供。
"""
import argparse,json,os,sys,tempfile,time,uuid
from pathlib import Path
import urllib.parse,urllib.request
from .runtime import resources

TRANSFER_LIMIT = 64 * 1024 * 1024
TRANSFER_TTL = 300
TRANSFER_MAX_FILES = 32
TRANSFER_MAX_BYTES = 256 * 1024 * 1024


class TransferCache:
    def __init__(self, worker):
        self.worker = worker
        self.files = {}
        self.total_bytes = 0

    def remember(self, path, size, url):
        key = urllib.parse.urlsplit(url).path.rsplit('/', 1)[-1] if url else None
        self.files[path] = (time.monotonic() + TRANSFER_TTL, size, key)
        self.total_bytes += size

    def remove(self, path):
        _, size, key = self.files[path]
        if key is not None:
            self.worker.samp_files.pop(key, None)
        try:
            path.unlink(missing_ok=True)
        except PermissionError:
            # Retry a file still locked by a Hub client's HTTP read on Windows.
            return
        del self.files[path]
        self.total_bytes -= size

    def close(self):
        # The HTTP listener is already stopped. Give in-flight file readers a
        # short window to release their handles before TemporaryDirectory cleanup.
        self.prune(closing=True)
        for _ in range(10):
            if not self.files:
                break
            time.sleep(.1)
            self.prune(closing=True)

    def prune(self, *, new_file=False, extra_bytes=0, closing=False):
        now = time.monotonic()
        count = TRANSFER_MAX_FILES - int(new_file)
        for path, (expires, _, _) in list(self.files.items()):
            if closing or expires <= now or len(self.files) > count or self.total_bytes + extra_bytes > TRANSFER_MAX_BYTES:
                self.remove(path)
        if new_file and (len(self.files) > count or self.total_bytes + extra_bytes > TRANSFER_MAX_BYTES):
            raise OSError('SAMP transfer cache is full')


def command(arguments):
    parser=argparse.ArgumentParser(prog='fitsviewer samp-bridge')
    parser.add_argument('--url',required=True,help='Forwarded viewer base URL, including any JupyterHub prefix and /fitsviewer/')
    parser.add_argument('--token',default=os.environ.get('FITSVIEWER_BRIDGE_TOKEN',''),help='Viewer token or Jupyter API token; environment variable is preferred')
    parser.add_argument('--poll',type=float,default=1.)
    parser.add_argument('--once',action='store_true',help='Connect, process one poll, then clean up (diagnostic)')
    args=parser.parse_args(arguments[1:])
    parsed=urllib.parse.urlsplit(args.url)
    if parsed.scheme not in ['http','https'] or not parsed.hostname:raise ValueError('Use an HTTP(S) viewer URL')
    # Exact prefix is preserved. / 保留 JupyterHub 和反向代理的完整路径前缀。
    token=args.token or urllib.parse.parse_qs(parsed.query).get('token',[''])[0]
    base=urllib.parse.urlunsplit((parsed.scheme,parsed.netloc,parsed.path.rstrip('/')+'/', '', ''))
    args.token=token
    headers={'Authorization':'token '+args.token,'X-Fitsviewer-Token':args.token} if args.token else {}
    _,_,web=resources();sys.path.insert(0,str(web/'python'))
    from fitsviewer_science import Worker
    from fitsviewer_samp import request as samp,file_url
    owner='bridge-'+uuid.uuid4().hex;sequence=0;received=0
    def api(operation,params):
        body=json.dumps({'operation':operation,'params':dict(params,_viewer_session=owner)},ensure_ascii=False).encode('utf-8')
        request=urllib.request.Request(urllib.parse.urljoin(base,'api/science'),body,dict(headers,**{'Content-Type':'application/json'}))
        with urllib.request.urlopen(request,timeout=35) as response:return json.load(response)
    def transfer(url,target):
        transfers.prune(new_file=True)
        request=urllib.request.Request(url,headers=headers if url.startswith(base) else {})
        with urllib.request.urlopen(request,timeout=30) as response,target.open('wb') as out:
            size=0
            while block:=response.read(512*1024):
                size+=len(block)
                if size>TRANSFER_LIMIT:raise ValueError('SAMP transfer exceeds 64 MiB')
                if transfers.total_bytes + size > TRANSFER_MAX_BYTES:
                    transfers.prune(new_file=True,extra_bytes=size)
                out.write(block)
        return size
    with tempfile.TemporaryDirectory(prefix='fitsviewer-samp-',ignore_cleanup_errors=True) as directory:
        worker=Worker(directory)
        transfers=TransferCache(worker)
        registered=False
        try:
            api('bridge_start',{})
            registered=True
            connection=samp(worker,{'action':'connect'})
            print(json.dumps({'connected':True,'profile':'standard','client_id':connection['client_id'],'remote_prefix':urllib.parse.urlsplit(base).path,'transfer_limit_mib':64}),flush=True)
            while True:
                transfers.prune()
                heartbeat=api('bridge_heartbeat',{})
                if heartbeat.get('command')=='disconnect':break
                events=api('bridge_poll',{'after':sequence})
                if events.get('command')=='disconnect':break
                sequence=events.get('latest',sequence)
                for event in events.get('events',[]):
                    values=dict(event.get('params') or {});path=event.get('path')
                    if path:
                        suffix=Path(str(path)).suffix
                        if suffix not in ['.fits','.fz','.gz','.fit','.fts','.vot','.xml','.csv','.dat','.txt']:suffix='.fits'
                        local=Path(directory)/('remote-'+uuid.uuid4().hex+suffix)
                        size=transfer(urllib.parse.urljoin(base,'api/file')+'?'+urllib.parse.urlencode({'path':path}),local)
                        values['url']=file_url(worker,local)
                        transfers.remember(local,size,values['url'])
                    samp(worker,{'action':'send','mtype':event['mtype'],'params':values,'recipient':event.get('recipient')})
                incoming=samp(worker,{'action':'events','after':received});received=incoming['latest']
                for event in incoming['events']:
                    values=dict(event['params']);path=None;downloaded=False
                    if event['mtype'] in ['image.load.fits','table.load.fits','table.load.votable','spectrum.load.ssa-generic'] and values.get('url'):
                        url=values['url'];parts=urllib.parse.urlsplit(url);suffix=Path(parts.path).suffix.lower()
                        if suffix not in ['.fits','.fz','.gz','.fit','.fts','.vot','.xml','.csv','.dat','.txt']:suffix='.vot' if event['mtype']=='table.load.votable' else '.fits'
                        if parts.scheme=='file':
                            if parts.netloc not in ['', 'localhost']:raise ValueError('Only local file URLs are accepted from the local Hub')
                            local=Path(urllib.request.url2pathname(parts.path)).resolve(strict=True)
                            if local.stat().st_size>TRANSFER_LIMIT:raise ValueError('SAMP transfer exceeds 64 MiB')
                        elif parts.scheme in ['http','https']:
                            local=Path(directory)/('hub-'+uuid.uuid4().hex+suffix)
                            transfers.remember(local,transfer(url,local),None)
                            downloaded=True
                        else:raise ValueError('SAMP resource must use file or HTTP(S)')
                        upload=urllib.request.Request(urllib.parse.urljoin(base,'api/bridge/upload')+'?'+urllib.parse.urlencode({'suffix':suffix,'owner':owner}),local.read_bytes(),dict(headers,**{'Content-Type':'application/octet-stream'}))
                        with urllib.request.urlopen(upload,timeout=45) as response:path=json.load(response)['path']
                        if downloaded:transfers.remove(local)
                        values.pop('url',None)
                    result=api('bridge_publish',{'mtype':event['mtype'],'params':values,'path':path})
                    if result.get('command')=='disconnect':return 0
                if args.once:break
                time.sleep(max(.2,min(args.poll,5.)))
        except KeyboardInterrupt:pass
        finally:
            try:
                worker.close()
            finally:
                try:
                    transfers.close()
                finally:
                    if registered:
                        for operation in ('bridge_stop','release_view'):
                            try:api(operation,{})
                            except Exception:pass
    return 0

