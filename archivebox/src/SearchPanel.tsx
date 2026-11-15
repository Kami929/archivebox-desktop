import {describeSearch} from './searchState';
import {useEffect,useState} from 'react';
import {invoke} from '@tauri-apps/api/core';
type Hit={id:string;name:string;folder:string;kind:string;archived_at:number;state:string;reason:string;snippet:string;available:boolean};
type Page={hits:Hit[];status:[string,number][];limited:boolean};
type Status={counts:[string,number][];error:string};
const labels:Record<string,string>={pending:'等待索引',indexing:'正在提取',indexed:'正文已索引',unsupported:'仅文件名',failed:'提取失败'};
function Highlight({text,query}:{text:string;query:string}){
  const start=text.toLowerCase().indexOf(query.toLowerCase());
  return start<0?<>{text}</>:<>{text.slice(0,start)}<mark>{text.slice(start,start+query.length)}</mark>{text.slice(start+query.length)}</>;
}
export default function SearchPanel({settings=false}:{settings?:boolean}){
  const [input,setInput]=useState('');
  const [query,setQuery]=useState('');
  const [sort,setSort]=useState(false);
  const [page,setPage]=useState<Page|null>(null);
  const [status,setStatus]=useState<Status|null>(null);
  const [error,setError]=useState('');
  const [notice,setNotice]=useState('');
  useEffect(()=>{
    let active=true;
    let running=false;
    setPage(null);
    const refresh=async()=>{
      if(running)return;
      running=true;
      try{
        const status=await invoke<Status>('index_status');
        const result=query&&!settings?await invoke<Page>('search_archive',{query,byTime:sort}):null;
        if(active){setStatus(status);setPage(result);setError('');}
      }catch(e){if(active)setError(String(e));}
      finally{running=false;}
    };
    void refresh();
    const timer=window.setInterval(()=>void refresh(),3000);
    return ()=>{active=false;window.clearInterval(timer);};
  },[query,sort,settings]);
  async function action(action:string,key:string){
    try{await invoke('manage_archive',{action,key,value:''});setNotice('');}
    catch(e){setNotice(String(e));}
  }
  const counts=status?.counts || [];
  const note=!settings&&page?describeSearch(counts,!page.hits.length):'';
  return <div className="search">
    {settings?<><h2>全文索引</h2><button onClick={async()=>{
      try{await invoke('rebuild_index');setNotice('已请求重建，后台将重新提取正文。');}catch(e){setError(String(e));}
    }}>重建索引</button><p>支持 PDF 文字层、DOCX 和 TXT。文件上限 32 MiB，单份解析上限 15 秒。</p>
    <p>TXT 支持 UTF-8、带 BOM 的 UTF-16；编码不明时需转换后重建。</p></>:<>
      <form onSubmit={e=>{e.preventDefault();setQuery(input.trim());}}>
        <input aria-label="搜索关键词" placeholder="搜索文件名或正文" maxLength={100} value={input} onChange={e=>setInput(e.target.value)}/>
        <button disabled={!input.trim()}>搜索</button>
      </form>
      <label>排序<select value={sort?'time':'relevance'} onChange={e=>setSort(e.target.value==='time')}>
        <option value="relevance">相关性，文件名优先</option><option value="time">归档时间</option>
      </select></label>
    </>}
    <p role="status">{counts.length?counts.map(([s,n])=>(labels[s]||s)+' '+n).join(' · '):'暂无归档记录'}</p>
    {status?.error && <p role="alert">{status.error}</p>}
    {error && <p role="alert">{error}</p>}{notice&&<p role="status">{notice}</p>}
    {!settings && query && !page && !error && <p>正在查询…</p>}
    {!settings && page && <>
      {note&&<p>{note}</p>}
      <ul>{page.hits.map(h=><li key={h.id}>
        <strong><Highlight text={h.name} query={query}/></strong>
        <small>{h.kind || '无扩展名'} · {h.folder} · {new Date(h.archived_at*1000).toLocaleString()}</small>
        <small>{labels[h.state] || h.state}{h.reason&&' · '+h.reason}</small>
        {h.snippet&&<p><Highlight text={h.snippet} query={query}/></p>}
        <button disabled={!h.available} onClick={()=>action('open',h.id)}>打开</button>
        <button disabled={!h.available} onClick={()=>action('reveal',h.id)}>定位</button>
      </li>)}</ul>
      {page.limited&&<p>当前显示前 200 个候选结果，请缩小关键词范围。</p>}
    </>}
  </div>;
}

