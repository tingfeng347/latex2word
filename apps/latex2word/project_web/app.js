"use strict";

const $ = (id) => document.getElementById(id);
const stages = {prepare:"项目预检",reference:"参考编译",convert:"DOCX 转换",render:"WPS 导出",verify:"差异检查",metrics:"降级统计"};
const statusNames = {queued:"排队中",running:"正在处理",completed:"检查已完成",failed:"运行失败",interrupted:"已中断"};
const stageNames = {not_run:"尚未执行",passed:"已执行",failed:"执行失败",skipped:"已跳过",running:"执行中",interrupted:"已中断"};
const artifactNames = {docx:"下载 DOCX",reference_pdf:"参考 PDF",target_pdf:"WPS 导出 PDF",searchable_pdf:"可搜索 PDF",acceptance_report:"差异报告",conversion_report:"转换报告",metrics:"降级统计",result:"完整结果",renderer_receipt:"WPS 回执",provenance:"运行版本",review_template:"人类审阅模板",pipeline_log:"运行日志",convert_log:"转换日志",render_log:"导出日志",verify_log:"检查日志"};
let token = "", jobs = [], selected = null, chosenFile = null, uploading = false, requestBusy = false, maxUpload = 0;

function el(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}
function bytes(n) { return n < 1024*1024 ? (n/1024).toFixed(1)+" KB" : (n/1024/1024).toFixed(1)+" MB"; }
function setMessage(text, error=false) { $("upload-message").textContent=text; $("upload-message").className="form-message"+(error?" error":""); }
function updateButton() { $("start-button").disabled=!chosenFile || !$("trusted").checked || uploading || !token; }
function choose(file) {
  chosenFile=file || null;
  $("file-info").textContent=file?file.name+" · "+bytes(file.size):"尚未选择文件";
  setMessage("");
  if(file && maxUpload && file.size>maxUpload) {
    setMessage("ZIP 超过上传上限 "+bytes(maxUpload)+"，请选择较小的项目压缩包。",true);
    chosenFile=null;
  }
  updateButton();
}
async function api(path, options={}) {
  const response=await fetch(path,{cache:"no-store",...options});
  const data=await response.json();
  if(!response.ok) throw new Error(data.error || "请求失败 ("+response.status+")");
  return data;
}
function renderHistory() {
  $("history-empty").hidden=jobs.length>0;
  const nodes=jobs.map(job=>{
    const li=el("li");
    const button=el("button",undefined,"job-select"+(job.id===selected?" selected":""));
    button.type="button";
    button.append(el("span",job.filename),el("small",statusNames[job.status] || job.status));
    button.addEventListener("click",()=>{selected=job.id; renderHistory(); renderJob(job); refreshLogs();});
    li.append(button); return li;
  });
  $("job-list").replaceChildren(...nodes);
}
function renderJob(job) {
  if(!job) return;
  $("empty-state").hidden=true; $("job-detail").hidden=false;
  $("job-filename").textContent=job.filename;
  const date=new Date(job.created_at).toLocaleString("zh-CN",{hour12:false});
  $("job-meta").textContent=date+" · "+(job.main || "自动识别主文件")+" · "+(job.engine || "自动识别引擎");
  const state=$("job-state");
  state.textContent=statusNames[job.status] || job.status;
  state.className="state"+(job.status==="running"||job.status==="queued"?" working":job.status==="failed"||job.status==="interrupted"||job.outcome==="not_accepted"?" issue":job.outcome==="accepted"?" good":"");
  const nodes=Object.entries(stages).map(([key,name],index)=>{
    const stage=job.stages[key] || {status:"not_run"};
    const current=job.status==="running" && job.current_stage===key;
    const status=current?"running":stage.status;
    const li=el("li",undefined,status);
    const icon=el("span",status==="passed"?"✓":status==="failed"||status==="interrupted"?"!":status==="skipped"?"–":String(index+1),"stage-icon");
    const copy=el("span",name,"stage-copy");
    copy.append(el("small",stageNames[status] || status));
    li.title=stage.error || stage.reason || (stage.seconds===undefined?"":stage.seconds+" 秒");
    li.append(icon,copy); return li;
  });
  $("stages").replaceChildren(...nodes);
  const terminal=["completed","failed","interrupted"].includes(job.status);
  $("progress-note").textContent=job.status==="queued"?"项目已保存。WPS 导出按顺序执行，请保持 WPS 可用。":job.status==="running"?"正在执行"+(stages[job.current_stage]||"项目准备")+(job.progress_basis==="pipeline_events"?"。":"。进度根据日志推断，完成后显示正式结果。"):"阶段“已执行”只表示流程完成；质量结论见下方检查结果。";
  $("verdict").hidden=!terminal;
  const verdict=$("verdict"); verdict.className="verdict";
  if(job.outcome==="accepted") {
    verdict.classList.add("accepted"); $("verdict-title").textContent="本次验收通过";
    $("verdict-body").textContent="机器检查通过，并已导入绑定本次产物的人类审阅结论。此结论仅适用于本次文件。";
  } else if(job.outcome==="needs_review") {
    verdict.classList.add("review"); $("verdict-title").textContent="机器检查通过，等待人类审阅";
    $("verdict-body").textContent="仍需检查可编辑性、公式与表格语义。尚无人类审阅，人工修复需求和耗时均未知；当前不能记为最终验收通过。";
  } else if(job.outcome==="not_accepted") {
    $("verdict-title").textContent="检查未通过，产物需要复核";
    const summaries=[];
    for(const [key,value] of Object.entries(job.stages)) if(value.status==="failed") summaries.push(stages[key]);
    $("verdict-body").textContent=(summaries.length?summaries.join("、")+"执行失败。":"已发现内容、版式或已报告的语义降级。")+" 可下载现有产物与报告定位问题。尚无人类修复记录，修复率与耗时未知。";
  } else {
    $("verdict-title").textContent=job.status==="interrupted"?"作业已中断":"流程没有完成";
    $("verdict-body").textContent="查看运行日志以确认缺少的依赖或失败步骤。修正后重新上传会创建新作业，保留本次记录。";
  }
  const errors=[job.error,job.pipeline_error];
  for(const [key,stage] of Object.entries(job.stages)) if(["failed","interrupted"].includes(stage.status)) errors.push(stages[key]+"："+(stage.error || stage.reason || "未完成"));
  $("failure-message").textContent=errors.filter(Boolean).join("\n");
  $("failure-message").hidden=!errors.some(Boolean);
  const downloads=job.artifacts.filter(a=>!["convert_log","render_log","verify_log"].includes(a.key));
  $("downloads").hidden=downloads.length===0;
  $("download-list").replaceChildren(...downloads.map(a=>{
    const link=el("a",artifactNames[a.key] || a.filename,"download-link"+(a.key==="docx"?" primary":""));
    link.href=a.url; link.download=a.filename; link.title=a.filename+" ("+bytes(a.bytes)+")"; return link;
  }));
}
async function refreshLogs() {
  if(!selected || !$("log-details").open) return;
  try {
    const data=await api("/api/jobs/"+selected+"/logs");
    $("logs").replaceChildren(...data.logs.flatMap(log=>[el("h4",log.title),el("pre",log.text || "日志尚无输出。") ]));
    if(!data.logs.length) $("logs").append(el("p","暂无日志。","muted"));
  } catch(error) { $("logs").replaceChildren(el("p",error.message,"muted")); }
}
async function refresh() {
  if(requestBusy || uploading) return; requestBusy=true;
  try {
    const data=await api("/api/jobs"); jobs=data.jobs;
    if(!selected && jobs.length) selected=jobs[0].id;
    renderHistory(); renderJob(jobs.find(j=>j.id===selected)); await refreshLogs();
  } catch(error) { setMessage("无法连接本地程序："+error.message+"。请确认程序仍在运行。",true); }
  finally {requestBusy=false;}
}
$("project-file").addEventListener("change",event=>choose(event.target.files[0]));
$("trusted").addEventListener("change",updateButton);
$("log-details").addEventListener("toggle",refreshLogs);
for(const type of ["dragenter","dragover"]) $("dropzone").addEventListener(type,event=>{event.preventDefault();$("dropzone").classList.add("dragging");});
for(const type of ["dragleave","drop"]) $("dropzone").addEventListener(type,event=>{event.preventDefault();$("dropzone").classList.remove("dragging");});
$("dropzone").addEventListener("drop",event=>choose(event.dataTransfer.files[0]));
$("upload-form").addEventListener("submit",async event=>{
  event.preventDefault(); if(!chosenFile || uploading) return;
  if(!chosenFile.name.toLowerCase().endsWith(".zip")) return setMessage("请选择完整项目的 ZIP 文件。",true);
  uploading=true; updateButton(); $("start-button").textContent="正在上传项目…"; setMessage("正在上传，请稍候。");
  try {
    const query=new URLSearchParams();
    if($("main-file").value.trim()) query.set("main",$("main-file").value.trim());
    if($("engine").value) query.set("engine",$("engine").value);
    const job=await api("/api/jobs?"+query,{method:"POST",headers:{"Content-Type":"application/zip","X-Filename":encodeURIComponent(chosenFile.name),"X-Project-Token":token,"X-Trusted-Project":"1"},body:chosenFile});
    selected=job.id; jobs.unshift(job); renderHistory(); renderJob(job); setMessage("项目已上传并进入转换队列。");
  } catch(error) { setMessage(error.message,true); }
  finally {uploading=false;$("start-button").textContent="开始转换并检查";updateButton();}
});
(async()=>{
  try {
    const config=await api("/api/bootstrap"); token=config.token; jobs=config.jobs; maxUpload=config.max_upload_bytes;
    $("upload-limit").textContent="ZIP 上传上限 "+Math.round(config.max_upload_bytes/1024/1024)+" MB；展开后的文件限制由项目预检执行。";
    if(jobs.length) selected=jobs[0].id;
    renderHistory(); renderJob(jobs.find(j=>j.id===selected)); updateButton();
  } catch(error) { setMessage("本地程序暂不可用："+error.message,true); }
  setInterval(refresh,1500);
})();
