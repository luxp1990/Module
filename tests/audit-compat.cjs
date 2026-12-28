'use strict';
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const vm = require('node:vm');
const assert = require('node:assert/strict');
const { test } = require('node:test');
const ROOT = path.resolve(__dirname, '..');
const DataStore = require('../src/main/data-store');
function fixture(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'module-compat-audit-'));
  const store = new DataStore(path.join(dir, 'tasks.json'));
  store._saveDelay = 60000;
  store._buildChildrenMap();
  t.after(() => { clearTimeout(store._saveTimeout); fs.rmSync(dir, {recursive:true, force:true}); });
  return store;
}

test('compat batch creation updates its immediate auto-planned parent', t => {
  const store = fixture(t);
  store.data.config.autoPlan = true;
  const parent = store.createTask({content:'parent'});
  store.batchCreateTasks([{content:'child', parentId:parent.id, deadline:'2026-11-30'}]);
  assert.equal(store.data.tasks.find(task => task.id === parent.id).deadline, '2026-11-30');
});

test('compat merge imports missing/newer notes and preserves newer local notes', t => {
  const store = fixture(t);
  const note = store.createNote({content:'local'});
  store.data.notes[0].updatedAt = '2026-11-12T00:00:00Z';
  store.importSnapshot({tasks:[], notes:[
    {...note, content:'old', updatedAt:'2020-01-01T00:00:00Z'},
    {id:'missing', content:'imported', updatedAt:'2026-11-12T00:00:00Z'},
  ]}, 'merge');
  assert.equal(store.getNotes().find(n=>n.id===note.id).content, 'local');
  assert.equal(store.getNotes().find(n=>n.id==='missing')?.content, 'imported');
  store.importSnapshot({tasks:[], notes:[{...note,content:'newer',updatedAt:'2099-01-01T00:00:00Z'}]}, 'merge');
  assert.equal(store.getNotes().find(n=>n.id===note.id).content, 'newer');
});

test('compat corrupt startup data is readable only after repair and never overwritten', async t => {
  const store = fixture(t);
  fs.writeFileSync(store.dataFile, '{broken-json');
  store.load();
  assert.throws(()=>store.getAll());
  assert.throws(()=>store.createTask({content:'must not save'}));
  assert.throws(()=>store._forceSaveSync());
  await assert.rejects(store._saveAsync());
  assert.equal(fs.readFileSync(store.dataFile,'utf8'), '{broken-json');
  fs.writeFileSync(store.dataFile, JSON.stringify({tasks:[],notes:[]}));
  store.load();
  assert.equal(store.createTask({content:'after recovery'}).content, 'after recovery');
});

test('compat cleanup returns deleted IDs and promoted child snapshots', t => {
  const store = fixture(t);
  const parent = store.createTask({content:'old parent'});
  const child = store.createTask({content:'survivor',parentId:parent.id});
  Object.assign(store.data.tasks.find(t=>t.id===parent.id), {completed:true, completedAt:'2000-01-01T00:00:00Z'});
  const result = store.cleanupOldCompleted();
  assert(result.deleted.includes(parent.id));
  assert.equal(result.promotedTasks.find(t=>t.id===child.id).parentId, null);
});

test('compat restoring a sixth-level task is rejected without changing it', t => {
  const store = fixture(t);
  let parentId = null;
  for(let i=0;i<6;i++) {
    const id='t'+i;
    store.data.tasks.push({id,content:id,parentId,completed:true});
    parentId=id;
  }
  store.data.tasks.slice(0,5).forEach(t=>{t.completed=false;});
  store._buildChildrenMap();
  const before=JSON.stringify(store.data.tasks);
  assert.throws(()=>store.uncompleteTask('t5'));
  assert.equal(JSON.stringify(store.data.tasks),before);
  assert.equal(store.data.tasks.find(t=>t.id==='t5').completed,true);
});

test('compat task undo preserves notes while import undo restores them', () => {
  const source=fs.readFileSync(path.join(ROOT,'src/main/main.js'),'utf8');
  const start=source.indexOf("ipcMain.handle('undo:undo'");
  const end=source.indexOf("ipcMain.handle('undo:clear'",start);
  for(const [label,expected] of [['新建任务','new note'],['导入数据','old note']]) {
    let undo;
    const sandbox={
      ipcMain:{handle:(_name,fn)=>{undo=fn;}},
      undoStack:[{label,data:{tasks:[],notes:[{content:'old note'}],weeklyReports:[],deletedWeeklyReports:[],config:{}}}],
      store:{data:{tasks:[],notes:[{content:'new note'}],weeklyReports:[],deletedWeeklyReports:[],config:{}},save(){}},
      broadcastDataChanged(){},
    };
    vm.runInNewContext(source.slice(start,end),sandbox);
    undo({sender:{}});
    assert.equal(sandbox.store.data.notes[0].content,expected,label);
  }
});

test('compat notifications request a full peer task reload and skip the sender', () => {
  const source=fs.readFileSync(path.join(ROOT,'src/main/main.js'),'utf8');
  const code=source.match(/function broadcastDataChanged\(patch, exceptSender = null\) \{[\s\S]*?\n\}/)[0];
  const sent=[];
  const peer={send:(_event,payload)=>sent.push(payload)};
  const sender={send:()=>{throw Error('sender echo');}};
  const sandbox={widgetWindow:{isDestroyed:()=>false,webContents:peer},mainWindow:{isDestroyed:()=>false,webContents:sender}};
  vm.runInNewContext(code+'\nglobalThis.broadcast=broadcastDataChanged;',sandbox);
  sandbox.broadcast({action:'TASKS_BATCH_COMPLETED',ids:['parent']},sender);
  assert.equal(sent[0].patch.reloadTasks,true);
});

test('compat Local IPC sends cascade deletion and full peer reload metadata', async t => {
  const store=fixture(t);
  const parent=store.createTask({content:'parent'});
  const child=store.createTask({content:'child',parentId:parent.id});
  const source=fs.readFileSync(path.join(ROOT,'src/main/local-ipc.js'),'utf8');
  const sandbox={require,module:{exports:{}},process,Buffer,console,setTimeout,clearTimeout};
  vm.runInNewContext(source+'\nmodule.exports.handle=handleIpcRequest;',sandbox);
  const changes=[];
  await sandbox.module.exports.handle({method:'tasks:delete',params:{id:parent.id}},store,patch=>changes.push(patch));
  assert(changes[0].payload.deleted.includes(child.id));
  assert.equal(changes[0].reloadTasks,true);
});

test('compat image grants are isolated by window and expire without invalidating other windows', () => {
  const Grants=require('../src/main/image-save-authorizations');
  let now=100;
  const grants=new Grants(()=>now);
  const first=grants.authorize(1,'first.png'),second=grants.authorize(2,'second.png');
  assert.throws(()=>grants.consume(2,'first.png',first));
  assert.throws(()=>grants.consume(1,'other.png',first));
  grants.consume(1,'first.png',first);
  assert.throws(()=>grants.consume(1,'first.png',first));
  grants.consume(2,'second.png',second);
  const expired=grants.authorize(1,'expired.png');
  now+=10*60*1000;
  assert.throws(()=>grants.consume(1,'expired.png',expired));
});

test('legacy batch completion delta applies the complete descendant payload', () => {
  const source=fs.readFileSync(path.join(ROOT,'src/renderer/app.js'),'utf8');
  const start=source.indexOf('function applyPeerDelta('),end=source.indexOf('_api.onDataChange',start);
  const state={tasks:[{id:'parent',completed:false},{id:'child',completed:false}]};
  const sandbox={window:{ModuleApp:{State:{state,patch: patch=>Object.assign(state,patch)}}}};
  vm.runInNewContext(source.slice(start,end)+'\nglobalThis.apply=applyPeerDelta;',sandbox);
  assert.equal(sandbox.apply({action:'TASKS_BATCH_COMPLETED',ids:['parent'],payload:{completed:[{id:'parent'},{id:'child'}]}}),true);
  assert(state.tasks.every(task=>task.completed));
});

test('compat merge honors report tombstones just like the native backend', t => {
  const store=fixture(t);
  store.data.deletedWeeklyReports=['2026-W45'];
  store.importSnapshot({tasks:[],notes:[],weeklyReports:[{weekId:'2026-W45',generatedAt:'2099-01-01T00:00:00Z',entries:[],count:0}]},'merge');
  assert.equal(store.getWeeklyReport('2026-W45'),undefined);
  assert(store.data.deletedWeeklyReports.includes('2026-W45'));
});

test('compat creation rejects missing or completed parents before adding invisible children', t => {
  const store=fixture(t);
  assert.throws(()=>store.createTask({content:'orphan',parentId:'missing'}));
  const parent=store.createTask({content:'completed parent'});
  store.completeTask(parent.id);
  assert.throws(()=>store.createTask({content:'hidden child',parentId:parent.id}));
  const before=JSON.stringify(store.data.tasks);
  assert.throws(()=>store.batchCreateTasks([{content:'valid root'},{content:'invalid child',parentId:'missing'}]));
  assert.equal(JSON.stringify(store.data.tasks),before);
});

test('compat rejected multi-field updates leave the task unchanged', t => {
  const store = fixture(t);
  const task = store.createTask({content:'original', deadline:'2026-11-10'});
  const before = JSON.stringify(store.getAll());
  assert.throws(() => store.updateTask(task.id, {
    content:'rejected title', deadline:'2026-11-12', order:'not a number',
  }), /order/);
  assert.equal(JSON.stringify(store.getAll()), before);
});

test('compat rejected batch reorder leaves every earlier move unchanged', t => {
  const store = fixture(t);
  const first = store.createTask({content:'first'});
  const second = store.createTask({content:'second'});
  const before = JSON.stringify(store.getAll());
  assert.throws(() => store.reorderTasks([
    {id:first.id, parentId:second.id, order:0},
    {id:second.id, parentId:first.id, order:0},
  ]));
  assert.equal(JSON.stringify(store.getAll()), before);
});

test('compat reorder rejects moves to missing or completed parents and preserves the root', t => {
  const store = fixture(t);
  const task = store.createTask({content:'root'});
  const done = store.createTask({content:'done'});
  store.completeTask(done.id);
  for (const parentId of ['missing-task', done.id]) {
    const before = JSON.stringify(store.getAll());
    assert.throws(() => store.reorderTasks([{id:task.id, parentId, order:0}]));
    assert.equal(JSON.stringify(store.getAll()), before);
  }
});

test('compat reorder validates the final arrangement and permits partial sort items', t => {
  const store = fixture(t);
  const first = store.createTask({content:'first'});
  const second = store.createTask({content:'second', parentId:first.id});
  // Temporarily looks like a cycle, but the completed batch swaps root and child.
  assert.equal(store.reorderTasks([
    {id:first.id, parentId:second.id, order:0},
    {id:second.id, parentId:null, order:0},
  ]), true);
  assert.equal(store.reorderTasks([{id:first.id, order:321}]), true);
  assert.equal(store.getAll().find(task => task.id === first.id).parentId, second.id);
});

test('offline MCP persists selected graph edges, rejects bad batches/patches and unlinks deleted tasks', async t => {
  const store = fixture(t);
  // Force offline before loading the bridge; the test cannot contact a running desktop.
  const ipcModule = require('../src/main/local-ipc');
  const mocked = t.mock.method(ipcModule, 'callLocalIpc', async () => { throw Error('offline'); });
  const bridgePath = require.resolve('../mcp-server/bridge');
  delete require.cache[bridgePath];
  const Bridge = require(bridgePath);
  t.after(() => { delete require.cache[bridgePath]; mocked.mock.restore(); });
  const bridge = new Bridge();
  bridge.dataFile = store.dataFile;
  const a = (await bridge.createTask({content:'a'})).task;
  const b = (await bridge.createTask({content:'b',predecessorIds:[a.id,' '+a.id+' ']})).task;
  const c = (await bridge.batchCreateTasks([{content:'c',predecessorIds:[b.id]}])).tasks[0];
  const read = () => JSON.parse(fs.readFileSync(store.dataFile)).tasks;
  assert.deepEqual(read().find(t=>t.id===b.id).predecessorIds,[a.id]);
  assert.deepEqual(c.predecessorIds,[b.id]);
  const bytes=fs.readFileSync(store.dataFile);
  await assert.rejects(bridge.updateTask(a.id,{predecessorIds:[c.id]}),/循环/);
  await assert.rejects(bridge.batchCreateTasks([{content:'ok'},{content:'bad',predecessorIds:['missing']}]),/不存在/);
  assert.deepEqual(fs.readFileSync(store.dataFile),bytes);
  await bridge.updateTask(c.id,{predecessorIds:[a.id,b.id]});
  await bridge.deleteTask(a.id);
  assert.deepEqual(read().find(t=>t.id===b.id).predecessorIds,[]);
  assert.deepEqual(read().find(t=>t.id===c.id).predecessorIds,[b.id]);
  assert(read().find(t=>t.id===b.id).updatedAt);
});
test('retention cleanup drops predecessor edges without removing surviving edges',t=>{
  const store=fixture(t);
  const a=store.createTask({content:'old'}), b=store.createTask({content:'keep'});
  const c=store.createTask({content:'successor',predecessorIds:[a.id,b.id]});
  Object.assign(store.data.tasks.find(t=>t.id===a.id),{completed:true,completedAt:'2000-01-01T00:00:00Z'});
  store.cleanupOldCompleted();
  assert.deepEqual(store.data.tasks.find(t=>t.id===c.id).predecessorIds,[b.id]);
});
test('picker preserves exact IDs when a concatenation is also a task name',()=>{
  const tasks=[{id:'a',content:'设计'},{id:'b',content:'评审'},{id:'c',content:'设计 评审'}];
  const window={ModuleApp:{State:{state:{tasks}}}}, document={getElementById:()=>null};
  vm.runInNewContext(fs.readFileSync(path.join(ROOT,'src/renderer/components/predecessor-picker.js'),'utf8'),{window,document});
  const p=window.ModuleApp.PredecessorPicker;
  p._initialized=true; p._input={value:'',focus(){}};
  p.open({predecessorIds:['a','b']},'x');
  assert.equal(p._input.value,'设计 评审');
  assert.deepEqual(Array.from(p.resolve().ids),['a','b']);
  p._input.value='评审'; assert.deepEqual(Array.from(p.resolve().ids),['b']);
  p.open({predecessorIds:['c']},'x');
  assert.deepEqual(Array.from(p.resolve().ids),['c']);
  p.open({predecessorIds:[]},'x');
  p._pickFromDropdown(tasks[0]); p._pickFromDropdown(tasks[1]);
  assert.deepEqual(Array.from(p.resolve().ids),['a','b']);
});

test('compat updateTask writes parentId and rejects invalid reparenting', t => {
  const store = fixture(t);
  const parent = store.createTask({content:'parent'});
  const child = store.createTask({content:'child'});
  store.updateTask(child.id, { parentId: parent.id });
  assert.equal(store.getAll().find(task => task.id === child.id).parentId, parent.id);

  const beforeCycle = JSON.stringify(store.getAll());
  assert.throws(() => store.updateTask(parent.id, { parentId: child.id }), /循环/);
  assert.equal(JSON.stringify(store.getAll()), beforeCycle);

  assert.throws(() => store.updateTask(child.id, { parentId: 'missing-task' }), /父任务不存在/);
  const done = store.createTask({content:'done'});
  store.completeTask(done.id);
  assert.throws(() => store.updateTask(child.id, { parentId: done.id }), /已完成/);
  assert.equal(store.getAll().find(task => task.id === child.id).parentId, parent.id);

  store.updateTask(child.id, { parentId: null });
  assert.equal(store.getAll().find(task => task.id === child.id).parentId, null);
});

test('Node MCP rejects arguments that fail the tool inputSchema', async t => {
  const { spawn } = require('node:child_process');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'module-mcp-schema-'));
  const dataFile = path.join(dir, 'tasks.json');
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));

  const child = spawn(process.execPath, [path.join(ROOT, 'mcp-server/server.js')], {
    env: { ...process.env, MODULE_DATA_PATH: dataFile },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  t.after(() => { child.kill(); });

  let nextId = 0;
  const pending = new Map();
  let buffer = '';
  child.stdout.setEncoding('utf8');
  child.stdout.on('data', chunk => {
    buffer += chunk;
    let newline;
    while ((newline = buffer.indexOf('\n')) >= 0) {
      const line = buffer.slice(0, newline).trim();
      buffer = buffer.slice(newline + 1);
      if (!line) continue;
      const message = JSON.parse(line);
      const waiter = pending.get(message.id);
      if (!waiter) continue;
      pending.delete(message.id);
      waiter(message);
    }
  });

  function send(method, params = {}) {
    return new Promise((resolve, reject) => {
      const id = ++nextId;
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`MCP timeout: ${method}`));
      }, 8000);
      pending.set(id, message => {
        clearTimeout(timer);
        resolve(message);
      });
      child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
    });
  }

  const missing = await send('tools/call', { name: 'create_task', arguments: {} });
  assert.equal(missing.result.isError, true);
  assert.match(missing.result.content[0].text, /missing required field "content"/);

  const badType = await send('tools/call', { name: 'get_tasks', arguments: { limit: 'five' } });
  assert.equal(badType.result.isError, true);
  assert.match(badType.result.content[0].text, /field "limit" must be an integer/);

  const created = await send('tools/call', {
    name: 'create_task',
    arguments: { content: 'schema-ok' },
  });
  assert.equal(created.result.isError, false);
  const listed = await send('tools/call', { name: 'get_tasks', arguments: { status: 'all', limit: 10 } });
  assert.equal(listed.result.isError, false);
  const payload = JSON.parse(listed.result.content[0].text);
  assert.equal(payload.tasks.some(task => task.content === 'schema-ok'), true);
});
