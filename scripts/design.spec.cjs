// Exercise the actual layout against the approved HTML reference at 100% DPI.
const {chromium}=require('../.tools/ui/node_modules/playwright-core');
const assert=require('node:assert/strict');
const local=path=>require('node:url').pathToFileURL(require('node:path').resolve(path)).href;
(async()=>{
 const browser=await chromium.launch({channel:'msedge',headless:true});
 try{
  const ref=await browser.newPage({viewport:{width:1500,height:900}});
  const app=await browser.newPage({viewport:{width:1148,height:676}});
  await ref.goto(local('design/14-accent/index.html')+'#presets');
  await app.addInitScript(()=>window.ipc={postMessage:()=>{}});
  await app.goto(local('app/ui/index.html'));
  const example=await ref.evaluate(()=>{
   const peer=k=>k==='l'?'local':k;
   const screens=k=>machineScreens(k).map(id=>{
    const [w,h]=size(id);
    return {id,number:+id.slice(1),rect:{x:0,y:0,w:w*8,h:h*8},rotation:0,dpi:96};
   });
   return {settings:{name:alias,target:'',client:false,mode:0,auto:false,startup:false,pin:null},
    book:{active:'0',presets:presets.map((p,i)=>({
     id:String(i),name:p.name,keep:p.keep,keys:combos[i],order:['p','local'],
     tiles:Object.entries(p.at).map(([id,[x,y]])=>{
      const {number,rect}=screens(id[0]).find(d=>d.id===id);
      return {peer:peer(id[0]),id,number,native:rect,area:{...rect,x:x*8,y:y*8}};
     })
    }))},
    local:screens('l'),running:true,trust:{p:'Студия',c:'Кабинет',d:'Гостиная',e:'Мастерская'},
    peers:['p','c','d'].map(id=>({id,name:machines[id].name,screens:screens(id),mode:0})),
    hosts:[],request:null,status:'',version:'0.1.0'};
  });
  // Accent and connection signal must stay independent in both roles.
  for(const client of [false,true]){
   await app.evaluate(()=>window.appendJournal([{time:'08:14:58',message:'Потеряна связь.',issue:true}]));
   const waiting=client?'Ожидание хоста':'Ожидание клиентов';
   const online=client?'Подключено':'Хост работает';
   for(const [running,count,color,label] of [
    [false,0,'rgb(255, 117, 125)',client?'Клиент остановлен':'Хост остановлен'],
    [true,0,'rgb(255, 203, 97)',waiting],
    ...(!client?[[true,2,'rgb(98, 222, 148)',online]]:[]),
    [true,1,'rgb(98, 222, 148)',online],
    [true,0,'rgb(255, 203, 97)',waiting],
    [true,1,'rgb(98, 222, 148)',online],
    [false,0,'rgb(255, 117, 125)',client?'Клиент остановлен':'Хост остановлен']
   ]){
    const peers=example.peers.slice(0,count);
    await app.evaluate(s=>window.syncState(s),{...example,settings:{...example.settings,client},running,peers});
    assert.equal(await app.locator('.stat .dot').evaluate(el=>getComputedStyle(el).backgroundColor),color);
    assert.equal(await app.locator('.stat [role=status]').textContent(),label);
    assert.equal(await app.locator('.brand svg').evaluate(el=>getComputedStyle(el).stroke),'rgb(137, 208, 232)');
   }
   const single={...example,book:{active:null,presets:[]},settings:{...example.settings,client},peers:[{...example.peers[0],granted:false,screens:[]}]};
   await app.evaluate(s=>window.syncState(s),single);
   assert.equal(await app.locator('.stat .dot').evaluate(el=>getComputedStyle(el).backgroundColor),'rgb(98, 222, 148)');
   assert.equal(await app.locator('.stat [role=status]').textContent(),online);
   await app.locator('#nav-journal').click();
   assert.equal(await app.locator('.issue14 span').first().evaluate(el=>getComputedStyle(el).color),'rgb(255, 198, 128)');
  }
  await app.evaluate(s=>window.syncState(s),example);
  await app.locator('#railEdit').click();
  const layout=(page,selector)=>page.evaluate(q=>{
   const w=document.querySelector('.window').getBoundingClientRect();
   return [...document.querySelectorAll(q)].map(el=>{
    const r=el.getBoundingClientRect(),s=getComputedStyle(el);
    return [r.x-w.x,r.y-w.y,r.width,r.height,s.color,s.backgroundColor,s.fontFamily,s.fontSize,s.fontWeight,s.border,s.borderRadius];
   }).sort((a,b)=>a[1]-b[1]||a[0]-b[0]);
  },selector);
  const compare=async selectors=>{
   for(const q of selectors){
    const expected=await layout(ref,q), actual=await layout(app,q);
    assert(expected.length,q);
    assert.deepEqual(actual,expected,q+' '+JSON.stringify({actual,expected}).slice(0,800));
   }
  };
  const blue='rgb(137, 208, 232)';
  const css=(page,q,prop)=>page.locator(q).first().evaluate((e,k)=>getComputedStyle(e)[k],prop);
  assert.equal(await css(app,'.roles .on','color'),blue);
  assert.equal(await css(app,'.rail .current','color'),blue);
  assert.equal(await css(app,'.action.start','backgroundColor'),blue);
  assert.equal(await app.locator('#hue,.palette,#iconExport,[data-do="exportIcon"]').count(),0);
  await compare(['.bar','.rail','.bottom','.list10','.entry10','.open10','.keys10','.mini10']);
  for(const k of [0,1]){
   for(const page of [ref,app])await page.locator('[data-open="'+k+'"]').click();
   // C-50 removes exactly one row from mockup 14. Keep all geometry comparisons.
   assert.equal(await app.locator('.rule08,#rule,#ruleInfo,#help08').count(),0);
   await ref.locator('aside .rule08').evaluate(el=>el.remove());
   await compare(['.bar','.rail','.bottom','.tool','#stage','.stage .tile',k===0?'#labels':'.span','#identify','#presetName','aside','.machineList','.machine','.tile .tagName']);
   for(const q of ['.stage .local','.stage .peer']){
    const colors=p=>p.locator(q).first().evaluate(el=>getComputedStyle(el).getPropertyValue('--color').trim().toLowerCase());
    assert.equal(await colors(app),await colors(ref));
   }
   for(const page of [ref,app])await page.locator('#back').click();
  }
  for(const page of [ref,app]){
   await page.locator('#nav-journal').click();
   await page.locator('#logSearch').focus();
  }
  await compare(['.journal14','.period14','#logSearch','#logRows','.rail .current']);
  assert.equal(await css(app,'#logSearch','outlineColor'),blue);
  assert.equal(await css(app,'#logSearch','outlineOffset'),await css(ref,'#logSearch','outlineOffset'));
  for(const page of [ref,app]){
   await page.locator('#nav-cog').click();
   await page.mouse.move(1,1);
  }
  await compare(['.settingGroup','.settingGroup .srow','.settingsFoot','.rail .current','[data-do="logs"]','.switch']);
  await app.locator('[data-do="autorun"]').click();
  await app.mouse.move(1,1);
  assert.equal(await css(app,'.switch[aria-checked=true]','backgroundColor'),blue);
  console.log('Preset list, square and six-display editor agree with reference geometry, font and colors');
 } finally {await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
