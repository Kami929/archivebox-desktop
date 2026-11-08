import {useEffect, useState} from 'react';
import {invoke} from '@tauri-apps/api/core';

type Status = {enabled:boolean; model:string; base:string; has_key:boolean; mask:string; models:string[]};
type TestResult = {ok:boolean; latency_ms:number; message:string};

export default function AiSettings() {
  const [status,setStatus]=useState<Status|null>(null);
  const [key,setKey]=useState('');
  const [busy,setBusy]=useState(false);
  const [notice,setNotice]=useState('');
  const [test,setTest]=useState<TestResult|null>(null);

  useEffect(()=>{
    invoke<Status>('ai_status').then(setStatus).catch(e=>setNotice(String(e)));
  },[]);

  async function save(next:{enabled?:boolean; model?:string}) {
    if(!status || busy) return;
    setBusy(true);
    try {
      setStatus(await invoke<Status>('ai_save_config',{
        enabled:next.enabled ?? status.enabled,
        model:next.model ?? status.model,
      }));
      setNotice('');
    } catch(e){setNotice(String(e));}
    finally{setBusy(false);}
  }

  async function saveKey() {
    if(!key.trim() || busy) return;
    setBusy(true);
    try {
      setStatus(await invoke<Status>('ai_save_key',{key}));
      setKey('');
      setNotice('已保存到 Windows 凭据管理器。');
    } catch(e){setNotice(String(e));}
    finally{setBusy(false);}
  }

  async function clearKey() {
    if(busy) return;
    setBusy(true);
    try {
      setStatus(await invoke<Status>('ai_clear_key'));
      setTest(null);
      setNotice('已清除保存的密钥。');
    } catch(e){setNotice(String(e));}
    finally{setBusy(false);}
  }

  async function runTest() {
    if(busy) return;
    setBusy(true);
    setTest(null);
    try {
      const result=await invoke<TestResult>('ai_test');
      setTest(result);
    } catch(e){setNotice(String(e));}
    finally{setBusy(false);}
  }

  if(!status) return <p>{notice||'正在读取设置…'}</p>;
  return <section className="ai">
    <h2>快速分类（DeepSeek，可选）</h2>
    <label><span>启用辅助分类</span>
      <input type="checkbox" checked={status.enabled} disabled={busy}
        onChange={e=>void save({enabled:e.target.checked})}/>
    </label>
    <label><span>模型</span>
      <select value={status.model} disabled={busy} onChange={e=>void save({model:e.target.value})}>
        {status.models.map(m=><option key={m}>{m}</option>)}
      </select>
    </label>
    <p>密钥保存在 Windows 凭据管理器，界面只显示掩码；日志、数据库和导出包都不含密钥。</p>
    <p>{status.has_key?`已保存密钥 ${status.mask}`:'尚未保存密钥。'}</p>
    <form onSubmit={e=>{e.preventDefault();void saveKey();}}>
      <input type="password" aria-label="DeepSeek API Key" placeholder="sk-…" value={key}
        autoComplete="off" onChange={e=>setKey(e.target.value)}/>
      <button disabled={busy||!key.trim()}>保存密钥</button>
      {status.has_key && <button type="button" disabled={busy} onClick={()=>void clearKey()}>清除密钥</button>}
    </form>
    <button disabled={busy||!status.has_key} onClick={()=>void runTest()}>测试连接</button>
    {test && <p role={test.ok?'status':'alert'}>{test.ok?'连接成功':'连接失败'}（{test.latency_ms} 毫秒）：{test.message}</p>}
    <p>发送目标固定为 {status.base}。只有你点击「快速分类」并确认后才会发送文件名和分类名，可选正文摘录每份最多 1000 字；拖放归档和后台索引不会触发请求。</p>
    {notice && <p role="alert">{notice}</p>}
  </section>;
}
