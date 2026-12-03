"""CLI side-effect and session round-trip regressions; no services or core are run."""
import importlib
import importlib.util
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

ROOT=Path(__file__).resolve().parents[1]
sys.dont_write_bytecode=True

class RuntimeEntrypoints(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.name='fitsviewer_runtime_entry_test'
        spec=importlib.util.spec_from_file_location(cls.name,ROOT/'jupyter/fitsviewer/__init__.py',submodule_search_locations=[str(ROOT/'jupyter/fitsviewer')])
        module=importlib.util.module_from_spec(spec);sys.modules[cls.name]=module;spec.loader.exec_module(module)
        cls.cli=importlib.import_module(cls.name+'.cli');cls.scientific=importlib.import_module(cls.name+'.scientific')
    @classmethod
    def tearDownClass(cls):
        for name in list(sys.modules):
            if name.startswith(cls.name):sys.modules.pop(name)
    def test_headless_flags_never_warm_a_jupyter_service(self):
        for flag in ['--packet','--inspect-json','--header-json','--measure-json','--validate-view','--build-info']:
            with self.subTest(flag=flag),patch.object(sys,'argv',['fitsviewer',flag,'science.fits']),patch.object(self.cli,'resources',return_value=(ROOT,ROOT/'bin/fitsviewer',ROOT/'web')),patch.object(self.cli,'load_settings',return_value={'viewer_port':0}),patch.object(self.cli,'process_environment',return_value={}),patch.object(self.cli,'_warm_jupyter') as warm,patch.object(self.cli.subprocess,'call',return_value=0) as call:
                with self.assertRaises(SystemExit) as error:self.cli.main()
                self.assertEqual(error.exception.code,0);warm.assert_not_called();call.assert_called_once()
    def test_session_keeps_selection_link_and_comparison_view(self):
        value={'schema':1,'mode':'PRO','selected':1,'secondary':0,'link':'Pixel','views':[{'path':'a.fits','hdu':0,'view':{}},{'path':'b.fits','hdu':1,'view':{'load_options':{'error_hdu':2,'error_kind':'variance'}},'comparison_view':{'zoom':2.,'pan':[14.,-2.],'fit':False}}]}
        def core(flag,path=None,value=None):return {'dataset':{'hdu':0}} if flag=='--inspect-json' else value
        with patch.object(self.scientific,'binary_json',side_effect=core):
            result=self.scientific.validate_session(value)
        self.assertEqual((result['selected'],result['secondary'],result['link']),(1,0,'Pixel'))
        self.assertEqual(result['views'][1]['comparison_view'],value['views'][1]['comparison_view'])
        self.assertEqual(result['views'][1]['view']['load_options']['error_hdu'],2)
    def test_invalid_comparison_view_is_rejected(self):
        value={'schema':1,'views':[{'path':'a.fits','view':{},'comparison_view':{'zoom':float('inf')}}]}
        with patch.object(self.scientific,'binary_json',return_value={'dataset':{'hdu':0}}),self.assertRaisesRegex(ValueError,'zoom'):
            self.scientific.validate_session(value)

    def test_launcher_sets_default_python_without_overriding_saved_selection(self):
        runtime=importlib.import_module(self.name+'.runtime')
        for inherited in ({}, {'FITSVIEWER_PYTHON': ''}):
            with self.subTest(inherited=inherited), patch.dict(runtime.os.environ,inherited,clear=True), \
                    patch.object(runtime,'resources',return_value=(ROOT,None,None)), \
                    patch.object(runtime,'runtime_dir',return_value=ROOT/'unused'):
                environment=runtime.process_environment()
                self.assertEqual(environment['FITSVIEWER_DEFAULT_PYTHON'],sys.executable)
                self.assertNotIn('FITSVIEWER_PYTHON',environment)

    def test_launcher_preserves_explicit_python_override(self):
        runtime=importlib.import_module(self.name+'.runtime')
        selected=str(ROOT/'custom'/'python')
        with patch.dict(runtime.os.environ,{'FITSVIEWER_PYTHON':selected},clear=True), \
                patch.object(runtime,'resources',return_value=(ROOT,None,None)), \
                patch.object(runtime,'runtime_dir',return_value=ROOT/'unused'):
            environment=runtime.process_environment()
        self.assertEqual(environment['FITSVIEWER_PYTHON'],selected)
        self.assertNotIn('FITSVIEWER_DEFAULT_PYTHON',environment)

    def test_remote_disconnect_exits_after_closing_hub_and_removing_transfers(self):
        import io
        import json
        from types import SimpleNamespace

        bridge=importlib.import_module(self.name+'.samp_bridge')
        for stop_operation in ('bridge_heartbeat','bridge_poll'):
            with self.subTest(operation=stop_operation):
                trace=[]
                served=[]
                owners=set()
                heartbeat_count=0
                poll_count=0

                def close():
                    trace.append('close')
                    self.assertTrue(served[0].is_file())

                def worker(directory):
                    return SimpleNamespace(samp_files={},close=close)

                def samp(_, params):
                    trace.append(params['action'])
                    if params['action']=='connect':
                        return {'client_id':'local-client'}
                    if params['action']=='events':
                        return {'latest':0,'events':[]}

                def file_url(instance,path):
                    served.append(path)
                    instance.samp_files['transfer']=path
                    return 'http://127.0.0.1/transfer'

                def open_url(request, timeout):
                    nonlocal heartbeat_count,poll_count
                    if '/api/file?' in request.full_url:
                        return io.BytesIO(b'fits payload')
                    payload=json.loads(request.data)
                    operation=payload['operation']
                    params=payload['params']
                    trace.append(operation)
                    owners.add(params['_viewer_session'])
                    result={}
                    if operation=='bridge_heartbeat':
                        heartbeat_count+=1
                        if heartbeat_count==2 and operation==stop_operation:
                            result={'command':'disconnect','connected':False}
                    elif operation=='bridge_poll':
                        poll_count+=1
                        if poll_count==1:
                            self.assertEqual(params['after'],0)
                            result={'latest':1,'events':[{'mtype':'image.load.fits','path':'sample.fits'}]}
                        else:
                            self.assertEqual(operation,stop_operation)
                            result={'command':'disconnect','connected':False}
                    elif operation=='bridge_stop':
                        self.assertFalse(served[0].exists())
                    return io.BytesIO(json.dumps(result).encode())

                modules={'fitsviewer_science':SimpleNamespace(Worker=worker),
                         'fitsviewer_samp':SimpleNamespace(request=samp,file_url=file_url)}
                with patch.dict(sys.modules,modules), patch.object(sys,'path',sys.path.copy()), \
                        patch.object(bridge,'resources',return_value=(ROOT,None,ROOT/'web')), \
                        patch.object(bridge.urllib.request,'urlopen',side_effect=open_url), \
                        patch.object(bridge.time,'sleep') as sleep, patch('sys.stdout',new_callable=io.StringIO):
                    def wait_once(_):
                        self.assertEqual(heartbeat_count,1)
                    sleep.side_effect=wait_once
                    self.assertEqual(bridge.command(['samp-bridge','--url','http://localhost/fitsviewer/']),0)
                sleep.assert_called_once()
                self.assertEqual(heartbeat_count,2)
                self.assertEqual(trace[-4:], [stop_operation,'close','bridge_stop','release_view'])
                self.assertEqual(len(owners),1)
                self.assertFalse(served[0].parent.exists())

    def test_transfer_cache_evicts_expired_and_over_budget_files(self):
        from tempfile import TemporaryDirectory
        from types import SimpleNamespace

        bridge=importlib.import_module(self.name+'.samp_bridge')
        for limit in ('ttl','count','bytes'):
            with self.subTest(limit=limit), TemporaryDirectory() as directory, \
                    patch.object(bridge.time,'monotonic',return_value=10) as clock, \
                    patch.object(bridge,'TRANSFER_MAX_FILES',1 if limit=='count' else 32), \
                    patch.object(bridge,'TRANSFER_MAX_BYTES',6 if limit=='bytes' else 100):
                worker=SimpleNamespace(samp_files={})
                cache=bridge.TransferCache(worker)
                old=Path(directory)/'old.fits'
                new=Path(directory)/'new.fits'
                old.write_bytes(b'old!')
                worker.samp_files['old']=old
                cache.remember(old,4,'http://127.0.0.1/old')
                clock.return_value=11
                if limit!='ttl':
                    cache.prune(new_file=True,extra_bytes=4)
                new.write_bytes(b'new!')
                worker.samp_files['new']=new
                cache.remember(new,4,'http://127.0.0.1/new')
                if limit=='ttl':
                    clock.return_value=10+bridge.TRANSFER_TTL
                cache.prune()
                self.assertFalse(old.exists())
                self.assertTrue(new.exists())
                self.assertEqual(worker.samp_files,{'new':new})
                self.assertEqual(cache.total_bytes,4)
                cache.prune(closing=True)
                self.assertFalse(new.exists())
                self.assertEqual(worker.samp_files,{})
                self.assertEqual(cache.total_bytes,0)


    def test_transfer_cache_retries_a_file_locked_during_shutdown(self):
        from tempfile import TemporaryDirectory
        from types import SimpleNamespace

        bridge=importlib.import_module(self.name+'.samp_bridge')
        with TemporaryDirectory() as directory:
            path=Path(directory)/'locked.fits'
            path.write_bytes(b'fits')
            worker=SimpleNamespace(samp_files={'locked':path})
            cache=bridge.TransferCache(worker)
            cache.remember(path,4,'http://127.0.0.1/locked')
            unlink=type(path).unlink

            def unlock_on_retry(target, *, missing_ok):
                self.assertEqual(worker.samp_files,{})
                if not sleep.called:
                    raise PermissionError('open HTTP reader')
                unlink(target,missing_ok=missing_ok)

            with patch.object(bridge.time,'sleep') as sleep, \
                    patch.object(type(path),'unlink',autospec=True,side_effect=unlock_on_retry):
                cache.close()
            sleep.assert_called_once()
            self.assertFalse(path.exists())
            self.assertEqual(cache.total_bytes,0)


if __name__=='__main__':unittest.main(verbosity=2)
