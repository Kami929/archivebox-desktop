import {useEffect, useState} from 'react';
import {invoke} from '@tauri-apps/api/core';
import QuickClassify from './QuickClassify';

const inbox = '待分类收件箱';
type Entry = {id:string; name:string; archived_at:number; updated_at:number; available:boolean; can_undo:boolean};
type Props = {
  folder:string; folders:string[]; revision:unknown; select:(folder:string)=>void;
  refresh:()=>Promise<void>; report:(message:string)=>void;
};

export default function FolderManager({folder,folders,revision,select,refresh,report}:Props) {
  const [rows,setRows]=useState<Entry[]>([]);
  const [name,setName]=useState('');
  const [target,setTarget]=useState('');
  const [busy,setBusy]=useState(false);
  const [confirm,setConfirm]=useState('');
  const [loadError,setLoadError]=useState('');
  const [loading,setLoading]=useState(false);
  const [selected,setSelected]=useState<string[]>([]);
  const [classify,setClassify]=useState(false);
  useEffect(()=>{
    let active=true;
    setLoading(!!folder);setRows([]);setLoadError('');setConfirm('');setTarget('');setName('');setSelected([]);setClassify(false);
    if(folder) invoke<Entry[]>('folder_entries',{folder}).then(data=>{
      if(active){setRows(data);setLoading(false);}
    }).catch(e=>{if(active){setLoadError(String(e));setLoading(false);}});
    return ()=>{active=false;};
  },[folder,revision]);

  async function act(action:string,key:string,value='') {
    if(busy)return;
    setBusy(true);
    try {
      await invoke('manage_archive',{action,key,value});
      if(action==='open'||action==='reveal')return;
      await refresh();
      if(action==='create'||action==='rename')select(value);
      if(action==='empty')select('');
      report('操作已完成。');
    }catch(e){report(String(e));}
    finally{setBusy(false);setConfirm('');}
  }
  if(!folder)return <form onSubmit={e=>{e.preventDefault();void act('create','',name);}}>
    <input aria-label="新分类名称" placeholder="新分类名称" value={name} onChange={e=>setName(e.target.value)}/>
    <button disabled={busy||!name.trim()}>新建分类</button>
  </form>;
  return <fieldset disabled={busy} className="management">
    <button onClick={()=>select('')}>返回全部分类</button>
    <button onClick={()=>refresh().catch(e=>report(String(e)))}>刷新</button>
    <h2 data-folder={folders.includes(folder)?folder:undefined}>{folder}</h2>
    {folder===inbox && <div className="quick">
      <button disabled={!selected.length} onClick={()=>setClassify(true)}>快速分类（已选 {selected.length} 项）</button>
      {!!selected.length && <button onClick={()=>setSelected([])}>清除选择</button>}
    </div>}
    {folder!==inbox && folders.includes(folder) && <div><input aria-label="新的分类名称" value={name} placeholder="新的分类名称" onChange={e=>setName(e.target.value)}/>
      <button disabled={!name.trim()} onClick={()=>act('rename',folder,name)}>重命名</button>
      {confirm==='empty'?<><button onClick={()=>act('empty',folder)}>确认删除空分类</button><button onClick={()=>setConfirm('')}>取消</button></>:
        <button onClick={()=>setConfirm('empty')}>删除空分类</button>}
    </div>}
    {loading?<p>正在读取文件…</p>:loadError?<p role="alert">{loadError}</p>:rows.length===0?<p>暂无归档记录</p>:<>
      <label>移动到 <select aria-label="目标分类" value={target} onChange={e=>setTarget(e.target.value)}>
        <option value="">选择分类</option>{folders.filter(f=>f!==folder).map(f=><option key={f}>{f}</option>)}
      </select></label>
      <ul>{rows.map(r=><li key={r.id || 'disk:'+r.name}>
        {folder===inbox && !!r.id && r.available && <label className="pick">
          <input type="checkbox" aria-label={'选择 '+r.name} checked={selected.includes(r.id)}
            onChange={()=>setSelected(list=>list.includes(r.id)?list.filter(x=>x!==r.id):[...list,r.id])}/>
          <span>选择</span></label>}
        <strong>{r.name}</strong>
        <small>{r.id?'归档于 '+new Date(r.archived_at*1000).toLocaleString():'磁盘文件 · 无历史归档时间'}</small>
        {!r.id?null:r.available?<div>
          <button onClick={()=>act('open',r.id)}>打开</button><button onClick={()=>act('reveal',r.id)}>定位</button>
          <button disabled={!target} onClick={()=>act('move',r.id,target)}>移动到所选分类</button>
          {r.can_undo && (confirm===r.id?<><p>撤销将删除此归档副本，源文件保留。</p>
            <button onClick={()=>act('undo',r.id)}>确认撤销</button><button onClick={()=>setConfirm('')}>取消</button></>:
            <button onClick={()=>setConfirm(r.id)}>撤销归档</button>)}
        </div>:<p>文件缺失、已替换或暂不可访问，请核对磁盘。</p>}
      </li>)}</ul></>}
    {classify && <QuickClassify ids={selected} report={report} onClose={()=>setClassify(false)}
      onApplied={async()=>{setSelected([]);await refresh();}}/>}
  </fieldset>;
}

