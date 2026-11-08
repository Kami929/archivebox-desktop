import React, {useEffect, useRef, useState} from 'react';
import {createRoot} from 'react-dom/client';
import {invoke} from '@tauri-apps/api/core';
import {listen} from '@tauri-apps/api/event';
import {getCurrentWindow} from '@tauri-apps/api/window';
import {getCurrentWebview} from '@tauri-apps/api/webview';
import './style.css';
import SearchPanel from './SearchPanel';
import FolderManager from './FolderManager';
import AiSettings from './AiSettings';

type View = 'box' | 'home' | 'settings' | 'search';
const win = getCurrentWindow();
const inbox = '待分类收件箱';
type Info = {root:string|null;folders:string[];missing_folders:string[];recent:[string,string,number][];attention:number};
type ResultRow = {name:string;ok:boolean;detail:string};
function dropFolder(x:number,y:number) {
  return document.elementFromPoint(x/window.devicePixelRatio,y/window.devicePixelRatio)
    ?.closest<HTMLElement>('[data-folder]')?.dataset.folder;
}

function App() {
  const [view, setView] = useState<View>('box');
  const [folder,setFolder]=useState('');
  const [pinned, setPinned] = useState(true);
  const [notice, setNotice] = useState('');
  const [hover, setHover] = useState('');
  const [info,setInfo]=useState<Info|null>(null);
  const [results,setResults]=useState<ResultRow[]>([]);
  const [busy,setBusy]=useState(false);
  const inFlight=useRef(false);
  const refresh=async()=>setInfo(await invoke<Info>('archive_info'));
  const pointer = useRef<{x:number; y:number; dragging:boolean} | null>(null);
  const fail = (error:unknown) => setNotice(String(error));
  const navigate = (screen:View) => invoke('open_screen', {screen}).catch(fail);

  useEffect(() => {
    const listeners = [
      listen<View>('archivebox:view', e => {setView(e.payload);setFolder('');}),
      listen<string>('archivebox:error', e => setNotice(e.payload)),
      listen<[string,number,number]>('archivebox:drop', async ({payload:[token,x,y]})=>{
        const folder=dropFolder(x,y);
        if(inFlight.current){setNotice('上一批正在复制，请稍后重新拖入。');return;}
        if(!folder){setNotice('请投放到收件箱或分类文件夹。');return;}
        inFlight.current=true;setBusy(true);setResults([]);
        try {
          const current=await invoke<Info>('archive_info');
          if(!current.root){setNotice('请先选择归档根目录，再重新拖入文件。');await navigate('settings');return;}
          setNotice('正在复制并校验文件…');await navigate('home');
          const rows=await invoke<ResultRow[]>('copy_drop',{token,folder});
          setResults(rows);setNotice('归档成功 '+rows.filter(r=>r.ok).length+' 项，失败 '+rows.filter(r=>!r.ok).length+' 项。');
          await refresh();
        }catch(error){fail(error);await navigate('home');}
        finally{inFlight.current=false;setBusy(false);}
      }),
      getCurrentWebview().onDragDropEvent(({payload}) => {
        setHover(payload.type === 'enter' || payload.type === 'over' ? dropFolder(payload.position.x,payload.position.y) || '' : '');
      })
    ];
    Promise.all(listeners).then(async () => {
      setView(await invoke<View>('current_screen'));
      const preference = localStorage.getItem('pin');
      if (preference !== null) await win.setAlwaysOnTop(preference === 'true');
      setPinned(await win.isAlwaysOnTop());
      await refresh();
    }).catch(fail);
    return () => {listeners.forEach(p => p.then(stop => stop()).catch(fail));};
  }, []);

  async function togglePin() {
    try {
      await win.setAlwaysOnTop(!pinned);
      const actual = await win.isAlwaysOnTop();
      localStorage.setItem('pin', String(actual));
      setPinned(actual);
    } catch (error) {fail(error);}
  }
  async function chooseRoot(){
    setBusy(true);
    try{const updated=await invoke<Info|null>('choose_archive_root');if(updated){setInfo(updated);setNotice('归档目录已就绪，可拖入文件。');await navigate('home');}}
    catch(error){fail(error);}finally{setBusy(false);}
  }
  if (view === 'box') return <button data-folder={inbox} className={'box '+(hover===inbox?'hover':'')}
    aria-label="展开归档盒" title={notice || '点击展开，按住拖动，右键打开设置'}
    onPointerDown={e => {
      if (e.button !== 0) return;
      pointer.current={x:e.clientX,y:e.clientY,dragging:false};
      e.currentTarget.setPointerCapture(e.pointerId);
    }}
    onPointerMove={e => {
      const p=pointer.current;
      if(p && e.buttons === 1 && !p.dragging && Math.hypot(e.clientX-p.x,e.clientY-p.y)>5){
        p.dragging=true;void win.startDragging().catch(fail);
      }
    }}
    onClick={()=>{if(!pointer.current?.dragging)void navigate('home');pointer.current=null;}}
    onContextMenu={e=>{e.preventDefault();void navigate('settings');}}>
    <span className="glyph" aria-hidden="true">▰</span>归档盒</button>;
  return <main>
    <header><button className="handle" title="拖动窗口" onPointerDown={()=>void win.startDragging().catch(fail)}>⠿</button>
      <strong>归档盒</strong><button onClick={()=>navigate('box')}>收起</button></header>
    <section><h1>{view==='home'?'归档面板':view==='search'?'搜索':'设置'}</h1>
      {view==='search'?<SearchPanel/>:view==='home' ? <>
        {!folder && <>
        <button onClick={()=>setFolder(inbox)} data-folder={inbox} className={'inbox '+(hover===inbox?'target':'')}><span>{inbox}</span><small>将文件拖到这里，保留源文件</small></button>
        {!info?.root && <button disabled={busy} onClick={chooseRoot}>选择专用归档根目录</button>}
        {info?.folders.filter(f=>f!==inbox).map(f=><button onClick={()=>setFolder(f)} key={f} data-folder={f} className={'folder '+(hover===f?'target':'')}>{f}</button>)}
        {info?.missing_folders.map(f=><button key={f} onClick={()=>setFolder(f)}>{f} · 目录待核对</button>)}
        </>}
        {info?.root && <FolderManager folder={folder} folders={info.folders} revision={info} select={setFolder} refresh={refresh} report={setNotice}/>}
        {!folder && results.length>0 && <details open><summary>本次投放结果</summary><ul>{results.map((r,i)=><li key={i}>{r.name} · {r.ok?'已复制为':'失败'} {r.detail}</li>)}</ul></details>}
        {!folder && <><h2>最近归档</h2>{info?.recent.length?<ul>{info.recent.map(([f,n,t],i)=><li key={i}>{f} / {n}<small>　{new Date(t*1000).toLocaleString()}</small></li>)}</ul>:<p>暂无归档记录</p>}</>}
      </> : <>
        <SearchPanel settings/>
        <AiSettings/>
        <h2>本地归档目录</h2>{info?.root?<p className="rootpath">{info.root}</p>:<button disabled={busy} onClick={chooseRoot}>选择专用归档根目录</button>}
        <p>目录确认后固定。归档副本保留为普通文件。</p>
        <label><span>悬浮盒置顶</span><input type="checkbox" checked={pinned} onChange={togglePin}/></label>
        <label><span>隐藏悬浮盒</span><button onClick={()=>win.hide().catch(fail)}>隐藏</button></label>
        <p>隐藏后可从系统托盘打开归档盒，或右键托盘图标退出。</p>
      </>}
      <aside role="status">{notice}</aside>
      {!!info?.attention && <aside>有 {info.attention} 项中断操作待核对，请保留归档目录中的文件。</aside>}
    </section>
    <footer><button aria-current={view==='home'?'page':undefined} onClick={()=>navigate('home')}>归档面板</button>
    <button aria-current={view==='search'?'page':undefined} onClick={()=>navigate('search')}>搜索</button>
    <button aria-current={view==='settings'?'page':undefined} onClick={()=>navigate('settings')}>设置</button></footer>
  </main>;
}
createRoot(document.getElementById('root')!).render(<App/>);
