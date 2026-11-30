// Opt-in smoke test against an installed Windows Codex. No account or external model is used.
// node tests/windows-codex.mjs target/release/narolink.exe
import assert from "node:assert/strict";
import {spawn, execFileSync} from "node:child_process";
import {createHmac} from "node:crypto";
import {mkdir, mkdtemp, readFile, rm, writeFile} from "node:fs/promises";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";

assert.equal(process.platform, "win32", "This smoke test needs Windows and a complete Codex installation.");
const exe = path.resolve(process.argv[2] ?? "target/release/narolink.exe");
const root = await mkdtemp(path.join(os.tmpdir(), "naro-windows-codex-"));
const marker = "NARO_WINDOWS_CODEX_OK";
const requests = [];
const outputs = [];
const server = http.createServer(async (req, res) => {
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  if (req.method !== "POST") {
    res.writeHead(200, {"Content-Type":"application/json"});
    res.end(JSON.stringify({object:"list",data:[]}));
    return;
  }
  try {
    const body = JSON.parse(Buffer.concat(chunks).toString());
    requests.push(body);
    const previous = (body.input ?? []).filter(item => item.type?.endsWith("tool_call_output"));
    outputs.push(...previous);
    const title = Boolean(body.text?.format?.schema?.properties?.title);
    const id = "naro-local-" + requests.length;
    const completed = previous.length > 0 || title;
    const message = title ? JSON.stringify({title:"Local Codex probe"}) : "Local probe finished.";
    const item = completed
      ? {type:"message",role:"assistant",id:"msg-"+id,content:[{type:"output_text",text:message}]}
      : {type:"custom_tool_call",call_id:"naro-shell-probe",name:"exec",
          input:`text(await tools.exec_command({cmd:"Write-Output ${marker}",max_output_tokens:256}));`};
    const events = [
      {type:"response.created",response:{id}},
      {type:"response.output_item.done",item},
      {type:"response.completed",response:{id,usage:{input_tokens:0,output_tokens:0,total_tokens:0}}},
    ];
    res.writeHead(200, {"Content-Type":"text/event-stream",Connection:"close"});
    res.end(events.map(event => `event: ${event.type}\ndata: ${JSON.stringify(event)}\n\n`).join(""));
  } catch (error) {
    res.writeHead(500);
    res.end(String(error));
  }
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const modelPort = server.address().port;

async function port() {
  const listener = net.createServer();
  await new Promise(resolve => listener.listen(0, "127.0.0.1", resolve));
  const value = listener.address().port;
  await new Promise(resolve => listener.close(resolve));
  return value;
}
async function waitFor(read, valid, label, timeout = 25000) {
  const deadline = Date.now() + timeout;
  let last;
  do {
    try { const value = await read(); if (valid(value)) return value; }
    catch (error) { last = error; }
    await new Promise(resolve => setTimeout(resolve, 100));
  } while (Date.now() < deadline);
  throw new Error(`Timeout: ${label}${last ? ": " + last : ""}`);
}

try {
  for (const [name, saved] of [
    ["auto", null],
    ["old-alias", path.join(os.homedir(), ".local", "bin", "codex.exe")],
    ["deleted-desktop-version", path.join(process.env.LOCALAPPDATA, "OpenAI", "Codex", "bin", "naro-deleted-version", "codex.exe")],
  ]) {
    const state = path.join(root, name, "state");
    const home = path.join(root, name, "codex");
    const workspace = path.join(root, name, "workspace");
    await Promise.all([state, home, workspace].map(dir => mkdir(dir, {recursive:true})));
    const config = path.join(state, "cli-paths.json");
    if (saved) await writeFile(config, JSON.stringify({codex:saved}));
    await writeFile(path.join(home, "config.toml"), `
model = "naro-local-probe"
model_provider = "naro-local"
[model_providers.naro-local]
name = "Naro local smoke test"
base_url = "http://127.0.0.1:${modelPort}/v1"
wire_api = "responses"
requires_openai_auth = false
request_max_retries = 0
stream_max_retries = 0
[features]
code_mode_only = true
hooks = false
plugins = false
apps = false
[analytics]
enabled = false
[feedback]
enabled = false
[cloud.skills]
enabled = false
`);
    const appPort = await port();
    const origin = `http://127.0.0.1:${appPort}`;
    const env = {...process.env, NAROLINK_PORT:String(appPort),NAROLINK_STATE_DIR:state,
      NAROLINK_RELAY_URL:"",NAROLINK_RELAY_TOKEN:"",NAROLINK_PUBLIC_URL:"",CODEX_HOME:home,
      NO_PROXY:"localhost,127.0.0.1",no_proxy:"localhost,127.0.0.1"};
    delete env.NAROLINK_CODEX_CLI;
    const child = spawn(exe, ["--web-only"], {env,cwd:workspace,windowsHide:true,stdio:["ignore","ignore","pipe"]});
    let stderr = "";
    child.stderr.on("data", data => { stderr += data; });
    const outputStart = outputs.length;
    try {
      await waitFor(() => fetch(origin+"/api/access"), response => response.ok, "Naro startup");
      const key = await readFile(path.join(state, "pairing.key"));
      const slot = Math.floor(Date.now()/300000);
      const code = String(createHmac("sha256",key).update("pair:"+slot).digest().readBigUInt64BE() % 100000000n).padStart(8,"0");
      const paired = await fetch(origin+"/api/pair", {method:"POST",headers:{Origin:origin,"Content-Type":"application/json"},body:JSON.stringify({code})});
      assert.equal(paired.status, 200, await paired.text());
      const cookie = paired.headers.get("set-cookie").split(";")[0];
      const request = await fetch(origin+"/api/runs", {method:"POST",headers:{Origin:origin,Cookie:cookie,"Content-Type":"application/json"},body:JSON.stringify({
        provider:"codex",cwd:workspace,model:"naro-local-probe",permission_mode:"request-approval",
        prompt:"Execute the harmless local PowerShell output probe once.",
      })});
      assert.equal(request.status,200,request.status === 200 ? "" : await request.text());
      const run = await request.json();
      const finished = await waitFor(async () => {
        const response = await fetch(origin+"/api/runs/"+run.id, {headers:{Cookie:cookie}});
        assert.equal(response.status,200);
        const snapshot = await response.json();
        if (snapshot.approval) {
          assert.ok(JSON.stringify(snapshot.approval).includes(marker), "Approve only this test's harmless output command");
          const option = snapshot.approval.options?.find(option => option.kind === "allow_once");
          const decision = option ? {option_id:option.id} : {allow:true};
          const approved = await fetch(origin+"/api/runs/"+run.id+"/approval", {method:"POST",headers:{Origin:origin,Cookie:cookie,"Content-Type":"application/json"},
            body:JSON.stringify({approval_id:snapshot.approval.id,...decision})});
          assert.equal(approved.status,204,await approved.text());
        }
        return snapshot;
      }, value => value.status !== "running", "Codex turn", 60000);
      assert.equal(finished.status,"complete",JSON.stringify(finished));
      const toolOutputs = outputs.slice(outputStart);
      const text = JSON.stringify(toolOutputs);
      console.log(name, "tool output:", text);
      assert.ok(toolOutputs.length > 0, "Expected an actual code-mode tool result");
      assert.ok(text.includes(marker), "PowerShell output marker missing");
      assert.ok(!/failed to spawn|Script failed|ReferenceError|TypeError/.test(text), text);
      if (saved) assert.equal((JSON.parse(await readFile(config))).codex,saved,"Discovery must not overwrite user settings");
      else await assert.rejects(readFile(config), {code:"ENOENT"});
      console.log(name, "PASS: Naro automatically selected a complete Codex and executed PowerShell through functions.exec");
    } catch (error) {
      console.error("Naro stderr:",stderr);
      throw error;
    } finally {
      try { execFileSync("taskkill.exe",["/PID",String(child.pid),"/T","/F"],{stdio:"ignore",windowsHide:true}); } catch {}
      if (child.exitCode === null) await new Promise(resolve => child.once("exit",resolve));
    }
  }
} finally {
  await new Promise(resolve => server.close(resolve));
  await rm(root, {recursive:true,force:true});
}
