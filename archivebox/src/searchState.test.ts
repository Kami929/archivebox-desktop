import {describe,it,expect} from 'vitest';
import {describeSearch} from './searchState';

describe('搜索索引状态提示',()=>{
  it('无待处理任务时区分空结果和命中结果',()=>{
    expect(describeSearch([['indexed',3]],true)).toBe('文件名和已索引正文中没有匹配。');
    expect(describeSearch([['indexed',3]],false)).toBe('');
    expect(describeSearch([],true)).toBe('文件名和已索引正文中没有匹配。');
  });
  it('将排队与正在提取合计，避免把未索引误报为没有匹配',()=>{
    expect(describeSearch([['pending',2],['indexing',3]],true)).toBe('已索引内容无匹配：5 个文件仍在提取正文，完成前只能按文件名命中，结果会自动更新。');
    expect(describeSearch([['pending',2]],false)).toBe('还有 2 个文件正在提取正文，结果会自动更新。');
  });
  it('同时说明不支持提取和提取失败，不把它们算作等待任务',()=>{
    const note=describeSearch([['unsupported',4],['failed',1],['indexed',8]],true);
    expect(note).toContain('4 个文件没有可提取的文字层，仅支持文件名检索。');
    expect(note).toContain('1 个文件正文提取失败，需先转换格式或在设置中重建索引。');
    expect(note).not.toContain('仍在提取');
  });
  it('零计数与未知状态不产生误导的等待提示',()=>{
    expect(describeSearch([['pending',0],['failed',0],['future',5]],false)).toBe('');
  });
});
