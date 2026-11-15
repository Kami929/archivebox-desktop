import {describe,it,expect} from 'vitest';
import {selectSuggestions,applicationItems,mergeOutcomes,failedIds} from './classificationState';

describe('分类选择与失败重试',()=>{
  it('只默认勾选后端确认的建议，其他状态保留人工处理',()=>{
    const state=selectSuggestions([
      {file_id:'a',category:'工作',status:'suggested'},
      {file_id:'b',category:'',status:'missing'},
      {file_id:'c',category:'',status:'invalid'},
    ]);
    expect(state.included).toEqual({a:true,b:false,c:false});
    expect(applicationItems(state.picked,state.included)).toEqual([{fileId:'a',category:'工作'}]);
  });
  it('尊重手动改分类、取消勾选和空分类',()=>{
    expect(applicationItems({a:'学习',b:'工作',c:''},{a:true,b:false,c:true})).toEqual([{fileId:'a',category:'学习'}]);
    expect(applicationItems({a:'工作'},{})).toEqual([]);
  });
  it('重试仅提交仍勾选且有分类的失败项，成功项不会再次移动',()=>{
    const outcomes=[{file_id:'a',ok:true},{file_id:'b',ok:false},{file_id:'c',ok:false}];
    expect(applicationItems({a:'工作',b:'学习',c:'工作'},{a:true,b:true,c:false},failedIds(outcomes))).toEqual([{fileId:'b',category:'学习'}]);
    expect(applicationItems({a:'工作'},{a:true},[])).toEqual([]);
  });
  it('重试结果替换旧失败且保留前次成功，不修改输入',()=>{
    const first=[{file_id:'a',ok:true,detail:'已移动'},{file_id:'b',ok:false,detail:'文件占用'}];
    const retry=[{file_id:'b',ok:true,detail:'重试成功'}];
    const merged=mergeOutcomes(first,retry);
    expect(merged).toEqual([first[0],retry[0]]);
    expect(failedIds(merged)).toEqual([]);
    expect(first[1].ok).toBe(false);
    expect(mergeOutcomes(first,[])).toEqual(first);
  });
  it('连续失败仍可重试，未返回的失败项也不会被丢失',()=>{
    const merged=mergeOutcomes([{file_id:'a',ok:false},{file_id:'b',ok:false}],[{file_id:'a',ok:false}]);
    expect(failedIds(merged)).toEqual(['a','b']);
  });
});
