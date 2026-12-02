// Bounded, opt-in actual CLI/model acceptance. Never runs from the ordinary test suite.
// Uses an isolated Naro state and tiny temporary Git workspace; no install/deploy.
import assert from 'node:assert/strict';
import {spawn,execFileSync} from 'node:child_process';
import {mkdtemp,mkdir,readFile,writeFile,realpath} from 'node:fs/promises';
import {createHmac,randomUUID} from 'node:crypto';
import net from 'node:net';import os from 'node:os';import path from 'node:path';
assert.equal(process.env.NARO_REAL_ACCEPTANCE,'1','Real CLI/model usage requires explicit opt-in');
const root=await realpath(await mkdtemp(path.join(os.tmpdir(),'naro-conversation-helpers-real-')));
const state=path.join(root,'state'),cwd=path.join(root,'workspace');await mkdir(state);await mkdir(cwd);execFileSync('git',['init','-q',cwd]);await writeFile(path.join(cwd,'note.txt'),'The reference total is 42.\n');
const socket=net.createServer();await new Promise(r=>socket.listen(0,'127.0.0.1',r));const port=socket.address().port;await new Promise(r=>socket.close(r));const origin='http://127.0.0.1:'+port;
const binary=path.resolve(process.argv[2]||'desktop/target/debug/narolink');
const env={...process.env,NAROLINK_STATE_DIR:state,NAROLINK_PORT:String(port),CLAUDECODE:'',NAROLINK_RELAY_URL:'',NAROLINK_RELAY_TOKEN:''};
for(const key of ['NARO_HELPERS_MOCK','NARO_COLLABORATION_CONNECTION_FILE','NARO_COLLABORATION_TOKEN'])delete env[key];
const app=spawn(binary,['--web-only'],{env,stdio:['ignore','ignore','pipe']});let stderr='',cookie='';app.stderr.on('data',b=>stderr+=b);
const delay=ms=>new Promise(r=>setTimeout(r,ms));const cases=[];
const report={kind:'REAL_NATIVE_CLI_AND_MODEL_NOT_MOCK',root,cases,limitations:['Bounded tiny-material investigation only; no product code modifications or production rollout.','Ordinary first-session title generation is an existing separate CLI invocation and not counted as a helper.']};
async function raw(route,body){const response=await fetch(origin+'/api'+route,{method:body===undefined?'GET':'POST',headers:{Origin:origin,Cookie:cookie,...(body===undefined?{}:{'Content-Type':'application/json'})},body:body===undefined?undefined:JSON.stringify(body),signal:AbortSignal.timeout(20000)});const text=await response.text();return{status:response.status,data:text?JSON.parse(text):null};}
async function api(route,body){const r=await raw(route,body);assert.ok(r.status===200||r.status===204,route+' '+JSON.stringify(r));return r.data;}
try{
 for(let n=0;n<150;n++){try{await api('/access');break}catch{await delay(100)}}
 const key=await readFile(state+'/pairing.key');const code=String(createHmac('sha256',key).update('pair:'+Math.floor(Date.now()/300000)).digest().readBigUInt64BE()%100000000n).padStart(8,'0');const paired=await fetch(origin+'/api/pair',{method:'POST',headers:{Origin:origin,'Content-Type':'application/json'},body:JSON.stringify({code})});assert.equal(paired.status,200);cookie=paired.headers.get('set-cookie').split(';')[0];
 const capabilities=await api('/collaboration-capabilities');report.capabilities=capabilities;
 const selected=process.env.NARO_REAL_HELPER_CASES||'claude:codex,codex:claude';
 for(const specification of selected.split(',')){
  const [parent,helper]=specification.split(':');assert.ok(['claude','codex'].includes(parent)&&['claude','codex'].includes(helper));
  const test={parent,helper,status:'RUNNING',approvals:[],started_at:new Date().toISOString()};cases.push(test);
  const catalog=await api('/models/'+helper+'?settings=true');test.catalog_default=catalog.default_model??null;
  const profile={id:randomUUID(),name:'Independent bounded reference check',provider:helper,model:null,reasoning_effort:null,fast_mode:null,permission_mode:null,read_only:true,purpose:'Independently check the supplied one-line reference'};
  const prompt='This is a bounded Naro integration acceptance. Do not edit files or use shell/network. The user explicitly requests the authorized '+helper+' helper. First call naro_helper_status to get the authorized profile ID. Use naro_start_helper exactly ONCE, operation_id a UUID, work_key="reference-check", scope="only the supplied one-line reference", goal="Independently identify the reference total", constraints="Read-only supplied materials; no file or shell access; at most one concise sentence", context="note.txt version supplied by the user: The reference total is 42.", allowed_actions="Reason only over the supplied material", expected_return="State the exact reference total and mention that no tests ran", assignment_reason="User explicitly requested an independent cross-engine check". Then naro_wait_helper for up to120seconds. If waiting for approval/question report it; if completed read its actual returned result and tell the user the reference total in one short sentence. Do not create native subagents, extra helpers, classification, plan, review or summary turns. If tools are not available state the limitation honestly.';
  report.current_case=test;
  const run=await api('/runs',{provider:parent,cwd,prompt,permission_mode:parent==='codex'?'request-approval':'manual',collaboration:{scope:'turn',profiles:[profile],max_helpers:1,max_attempts:1,timeout_seconds:180}});test.parent_run_id=run.id;
  const deadline=Date.now()+240000;let done=false;
  while(Date.now()<deadline){
   const snap=await api('/runs/'+run.id);test.parent_status=snap.status;test.parent_session_id=snap.session_id??null;test.output=snap.replies?.map(r=>r.text).join('\n')??snap.output;test.error=snap.error;
   const cs=await api('/collaborations?run_id='+run.id);if(cs[0]){test.collaboration_id=cs[0].id;test.collaboration=cs[0];}
   if(snap.approval){
    const approval=snap.approval;
    // The explicit acceptance authorizes only these Naro tool calls. No shell/file/network approval is auto-granted.
    const text=approval.title+' '+approval.details;
    if(/naro_(helper_status|start_helper|wait_helper|message_helper|stop_helper)/.test(text)&&!/Bash|shell|exec_command/i.test(approval.title)){
     await api('/runs/'+run.id+'/approval',{approval_id:approval.id,allow:true});test.approvals.push({title:approval.title,scope:'allow_once'});
    }else{test.status='BLOCKED_UNEXPECTED_APPROVAL';await api('/runs/'+run.id+'/approval',{approval_id:approval.id,allow:false});break;}
   }
   if(snap.status!=='running'){done=true;break;}await delay(400);
  }
  if(!done){await api('/runs/'+run.id+'/stop',{});test.status=test.status==='RUNNING'?'TIMEOUT_STOP_REQUESTED':test.status;}
  const cs=await api('/collaborations?run_id='+run.id);if(cs[0])test.collaboration=cs[0];
  const c=test.collaboration;const h=c?.helpers?.[0];
  if(done&&test.parent_status==='complete'&&c?.launch_count===1&&c.helpers.length===1&&h?.status==='completed'&&h.session_id&&h.session_id!==test.parent_session_id&&h.delivery==='tool_result'&&h.output.includes('42')&&test.output.includes('42'))test.status='PASS';
  else if(test.status==='RUNNING')test.status='FAILED_OR_BLOCKED';
  await writeFile(root+'/report.json',JSON.stringify(report,null,2));console.log('REAL_HELPER_CASE',specification,test.status,'launches',c?.launch_count,'helper',h?.status);
 }
 report.result=cases.every(c=>c.status==='PASS')?'PASS':'FAILED_OR_BLOCKED';
}finally{
 app.kill('SIGTERM');await writeFile(root+'/report.json',JSON.stringify(report,null,2));await writeFile(root+'/host.stderr.log',stderr);console.log('REAL_HELPERS_REPORT',root+'/report.json');
}
if(report.result!=='PASS')process.exitCode=1;
