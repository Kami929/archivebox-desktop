import {useEffect, useState, type ReactNode} from 'react';
import {invoke} from '@tauri-apps/api/core';

type PreviewFile = {file_id:string; name:string; kind:string; state:string; reason:string; excerpt:string; body_ready:boolean};
type Preview = {files:PreviewFile[]; categories:string[]; service:string; model:string; enabled:boolean; has_key:boolean; max_excerpt:number; skipped:string[]};
type Suggestion = {file_id:string; name:string; category:string; reason:string; status:string; detail:string};
type Suggested = {items:Suggestion[]; skipped:string[]; latency_ms:number};
type Outcome = {file_id:string; name:string; ok:boolean; detail:string};

type Props = {ids:string[]; report:(message:string)=>void; onClose:()=>void; onApplied:()=>Promise<void>};

export default function QuickClassify({ids,report,onClose,onApplied}:Props) {
  const [preview,setPreview]=useState<Preview|null>(null);
  const [includeBody,setIncludeBody]=useState(false);
  const [phase,setPhase]=useState<'confirm'|'sending'|'review'|'applying'|'done'>('confirm');
  const [suggestions,setSuggestions]=useState<Suggestion[]>([]);
  const [picked,setPicked]=useState<Record<string,string>>({});
  const [included,setIncluded]=useState<Record<string,boolean>>({});
  const [outcomes,setOutcomes]=useState<Outcome[]>([]);
  const [latency,setLatency]=useState(0);
  const [error,setError]=useState('');

  useEffect(()=>{
    let active=true;
    invoke<Preview>('ai_preview',{ids})
      .then(data=>{if(active)setPreview(data);})
      .catch(e=>{if(active)setError(String(e));});
    return ()=>{active=false;};
  },[ids]);

  function accept(answer:Suggested) {
    const next:Record<string,string>={};
    const on:Record<string,boolean>={};
    answer.items.forEach(item=>{
      next[item.file_id]=item.category;
      on[item.file_id]=item.status==='suggested';
    });
    setSuggestions(answer.items);
    setPicked(next);
    setIncluded(on);
    setLatency(answer.latency_ms);
    setOutcomes([]);
    setPhase('review');
  }

  async function send() {
    setPhase('sending');
    setError('');
    try {
      const answer=await invoke<Suggested>('ai_suggest',{ids,includeBody,consent:true});
      accept(answer);
    } catch(e) {
      setError(String(e));
      setPhase('confirm');
    }
  }

  async function cancel() {
    try { await invoke('ai_cancel'); } catch { /* the request may already be gone */ }
  }

  async function apply(only?:string[]) {
    const items=Object.entries(picked)
      .filter(([id,category])=>!!category && !!included[id] && (!only || only.includes(id)))
      .map(([fileId,category])=>({fileId,category}));
    if(!items.length){setError('请至少勾选一条建议并选择分类。');return;}
    setPhase('applying');
    setError('');
    try {
      const result=await invoke<Outcome[]>('ai_apply',{items});
      setOutcomes(current=>{
        const map=new Map(current.map(o=>[o.file_id,o]));
        result.forEach(o=>map.set(o.file_id,o));
        return [...map.values()];
      });
      const failed=result.filter(o=>!o.ok);
      setPhase('done');
      report(failed.length?`已应用 ${result.length-failed.length} 项，${failed.length} 项未完成。`:`已应用 ${result.length} 项分类。`);
    } catch(e) {
      setError(String(e));
      setPhase('review');
    }
  }

  const shell=(children:ReactNode)=><div className="modal"><div className="sheet">{children}</div></div>;
  const close=async()=>{await onApplied(); onClose();};

  if(error && phase==='confirm') return shell(<>
    <h2>快速分类</h2>
    <p role="alert">{error}</p>
    <button onClick={()=>void close()}>关闭</button>
  </>);
  if(!preview) return shell(<><h2>快速分类</h2><p>正在读取所选文件…</p><button onClick={onClose}>取消</button></>);

  if(phase==='confirm') {
    const blocked=!preview.enabled?'DeepSeek 快速分类未启用，请先在设置中开启。':!preview.has_key?'请先在设置中保存 DeepSeek API Key。':!preview.categories.length?'请先新建至少一个分类文件夹。':'';
    return shell(<>
      <h2>快速分类</h2>
      <p>目标服务：{preview.service} · 模型 {preview.model}</p>
      <p>将处理 {preview.files.length} 个文件；候选分类：{preview.categories.join('、')||'无'}</p>
      <p>将发送：文件名和候选分类名称{includeBody?`，以及每份最多 ${preview.max_excerpt} 字的正文摘录`:'（不含正文）'}。请求由你的 DeepSeek 账户计费。</p>
      <label><span>附带正文摘录</span>
        <input type="checkbox" checked={includeBody} onChange={e=>setIncludeBody(e.target.checked)}/>
      </label>
      <ul>{preview.files.map(f=><li key={f.file_id}>
        <strong>{f.name}</strong>
        <small>{f.body_ready?(includeBody?f.excerpt.slice(0,160):'正文可用，未勾选不发送'):'正文未就绪，仅按文件名分类'}</small>
      </li>)}</ul>
      {!!preview.skipped.length && <p role="alert">{preview.skipped.join('；')}</p>}
      {blocked && <p role="alert">{blocked}</p>}
      {error && <p role="alert">{error}</p>}
      <button disabled={!!blocked} onClick={()=>void send()}>发送分类请求</button>
      <button onClick={onClose}>取消</button>
    </>);
  }

  if(phase==='sending') return shell(<>
    <h2>正在请求分类建议…</h2>
    <p>已发送 {preview.files.length} 个文件的名称{includeBody?'和正文摘录':''}。可取消本次请求。</p>
    <button onClick={()=>void cancel()}>取消请求</button>
  </>);

  if(phase==='review') return shell(<>
    <h2>分类建议</h2>
    <p>{suggestions.length} 项建议，用时 {latency} 毫秒。可修改、跳过或只勾选部分。</p>
    <ul>{suggestions.map(item=><li key={item.file_id}>
      <label className="pick"><input type="checkbox" checked={!!included[item.file_id]}
        onChange={e=>setIncluded({...included,[item.file_id]:e.target.checked})}/><span>{item.name}</span></label>
      <select aria-label={`${item.name} 的分类`} value={picked[item.file_id]||''}
        onChange={e=>setPicked({...picked,[item.file_id]:e.target.value})}>
        <option value="">待人工判断</option>
        {preview.categories.map(c=><option key={c}>{c}</option>)}
      </select>
      {item.reason && <small>理由：{item.reason}</small>}
      {item.status!=='suggested' && <small>{item.detail}</small>}
    </li>)}</ul>
    {error && <p role="alert">{error}</p>}
    <button onClick={()=>void apply()}>应用所选</button>
    <button onClick={()=>setPhase('confirm')}>返回修改</button>
    <button onClick={onClose}>取消</button>
  </>);

  const failed=outcomes.filter(o=>!o.ok);
  return shell(<>
    <h2>{phase==='applying'?'正在应用…':'分类结果'}</h2>
    <ul>{outcomes.map(o=><li key={o.file_id}>{o.name} · {o.ok?'已移动':'失败'}：{o.detail}</li>)}</ul>
    {error && <p role="alert">{error}</p>}
    {phase==='done' && <>
      {!!failed.length && <button onClick={()=>void apply(failed.map(o=>o.file_id))}>重试未完成项</button>}
      <button onClick={()=>void close()}>完成</button>
    </>}
  </>);
}
