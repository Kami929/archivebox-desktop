type Pending={waiting:number;unsupported:number;failed:number};
export function describeSearch(counts:readonly (readonly [string,number])[],empty:boolean){
  const tally=(state:string)=>counts.find(([key])=>key===state)?.[1] ?? 0;
  const {waiting,unsupported,failed}:Pending={waiting:tally('pending')+tally('indexing'),unsupported:tally('unsupported'),failed:tally('failed')};
  const parts:string[]=[];
  if(waiting>0)parts.push(empty?`${waiting} 个文件仍在提取正文，完成前只能按文件名命中，结果会自动更新。`:`还有 ${waiting} 个文件正在提取正文，结果会自动更新。`);
  if(unsupported>0)parts.push(`${unsupported} 个文件没有可提取的文字层，仅支持文件名检索。`);
  if(failed>0)parts.push(`${failed} 个文件正文提取失败，需先转换格式或在设置中重建索引。`);
  if(!parts.length)return empty?'文件名和已索引正文中没有匹配。':'';
  return (empty?'已索引内容无匹配：':'')+parts.join('');
}
