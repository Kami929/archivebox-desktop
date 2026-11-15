type Suggestion = {file_id:string; category:string; status:string};
type Outcome = {file_id:string; ok:boolean};

export function selectSuggestions(items:readonly Suggestion[]) {
  const picked:Record<string,string>={};
  const included:Record<string,boolean>={};
  items.forEach(item=>{
    picked[item.file_id]=item.category;
    included[item.file_id]=item.status==='suggested';
  });
  return {picked,included};
}

export function applicationItems(picked:Record<string,string>,included:Record<string,boolean>,only?:readonly string[]) {
  return Object.entries(picked)
    .filter(([id,category])=>!!category && !!included[id] && (!only || only.includes(id)))
    .map(([fileId,category])=>({fileId,category}));
}

export function mergeOutcomes<T extends Outcome>(current:readonly T[],result:readonly T[]):T[] {
  const map=new Map(current.map(item=>[item.file_id,item]));
  result.forEach(item=>map.set(item.file_id,item));
  return [...map.values()];
}

export function failedIds(outcomes:readonly Outcome[]) {
  return outcomes.filter(item=>!item.ok).map(item=>item.file_id);
}
