"use strict";
const $ = selector => document.querySelector(selector);
const esc = value => String(value ?? "").replace(/[&<>"']/g, ch => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[ch]));
const theme=$("#theme");
const themeKey="gw-theme";
const prefersDark=matchMedia("(prefers-color-scheme: dark)");
let savedTheme;
try{savedTheme=localStorage.getItem(themeKey)}catch{}
function applyTheme(){
  const dark=savedTheme==="dark" || (savedTheme!=="light" && prefersDark.matches);
  document.documentElement.style.colorScheme=dark?"dark":"light";
  theme.setAttribute("aria-checked",String(dark));
  theme.firstElementChild.textContent=dark?"Dark":"Light";
}
applyTheme();
prefersDark.addEventListener("change",applyTheme);
theme.onclick=()=>{
  savedTheme=theme.getAttribute("aria-checked")==="true"?"light":"dark";
  applyTheme();
  try{localStorage.setItem(themeKey,savedTheme)}catch{}
};
const paths = {
  Copy:"M9 9h11v12H9z M15 6V3H4v12h2",
  Chevron:"M6 9l6 6 6-6",Check:"M5 12l4 4L19 6",
  Edit:"M14 5l5 5M4 20l5-1L21 7l-4-4L5 15z",
  Trash:"M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7",
  Grip:"M9 5h.2M15 5h.2M9 12h.2M15 12h.2M9 19h.2M15 19h.2",
  More:"M5 12h.2M12 12h.2M19 12h.2",
  Portfolio:"M3 5h18v15H3z M3 9h18 M15 12h6v5h-6z",
  Wallets:"M3 7l14-4v4 M3 7h18v14H3z M16 14h2",
  Statistics:"M4 20v-7h3v7z M11 20V4h3v16z M18 20V9h3v11z",
  Contacts:"M8 8a4 4 0 1 0 8 0a4 4 0 1 0-8 0M4 21v-2a5 5 0 0 1 5-5h6a5 5 0 0 1 5 5v2",
  Networks:"M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M2 12h20M12 2q-9 10 0 20q9-10 0-20",
  Send:"M5 19 19 5 M6 5h13v13",Receive:"M19 5 5 19M5 6v13h13",Swap:"M3 8h17l-4-4M21 16H4l4 4",
  History:"M3 4v6h6M3.5 10a9 9 0 1 1 1 7M12 7v5l3 2",
  Refresh:"M20 11a8 8 0 1 0-2 7M20 4v7h-7",Hide:"M2 12Q12-3 22 12Q12 27 2 12M9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0",
  Lock:"M5 10h14v11H5z M8 10V7a4 4 0 1 1 8 0v3",Add:"M12 4v16M4 12h16",Close:"M5 5l14 14M19 5 5 19"
};
const icon = name => '<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8"><path d="'+paths[name]+'"/></svg>';
const waves = Array.from({length:26},(_,i)=>'<ellipse cx="220" cy="205" rx="'+(94+i*4.6)+'" ry="'+(79+i*2.7)+'" transform="rotate('+i*5+' 220 205)" stroke="#b9aaff" stroke-opacity="'+(.56-i*.014)+'" stroke-width="1.2" fill="none"/>').join("");
$("#contour").innerHTML=waves;
const dialog=$("#dialog");
let socket, revision, view, pending=false, section="Portfolio", timer;
const more=$("#more");
function closeOptions(){
  more.setAttribute("aria-expanded","false");
}
more.onclick=()=>more.setAttribute("aria-expanded",String(more.getAttribute("aria-expanded")!=="true"));
document.addEventListener("click",e=>{
  if(!e.target.closest("#more,#options")) closeOptions();
  const picker=$("#walletSelect[open]");
  if(picker && !e.target.closest("#walletSelect summary"))picker.open=false;
});
document.addEventListener("keydown",e=>{
  const picker=$("#walletSelect[open]");
  if(picker && e.key==="Escape"){
    picker.open=false;
    picker.querySelector("summary").focus();
  }
  if(picker && picker.contains(e.target) && ["ArrowUp","ArrowDown"].includes(e.key)){
    e.preventDefault();
    const choices=[...picker.querySelectorAll("button")];
    const i=choices.indexOf(e.target);
    const next=i<0?(e.key==="ArrowDown"?0:choices.length-1):i+(e.key==="ArrowDown"?1:-1);
    choices[(next+choices.length)%choices.length].focus();
  }
  if(e.key==="Escape" && more.getAttribute("aria-expanded")==="true"){
    closeOptions();
    more.focus();
  }
});
function dismissToast(){
  clearTimeout(timer);
  $("#toast").hidden=true;
  $("#toastMessage").textContent="";
}
$("#dismiss").onclick=dismissToast;
function toast(text) {
  const node=$("#toast");
  $("#toastMessage").textContent=text;
  node.hidden=false;
  clearTimeout(timer);
  timer=setTimeout(dismissToast,4600);
}
let reloadCode, pendingReceive;
function disconnect(closeCode=1000){
  $('form[data-submit="import"]')?.reset();
  cropImage?.close();
  cropImage=null;
  if(socket){ socket.onclose=socket.onmessage=null; socket.close(closeCode); }
  socket=view=revision=reloadCode=pendingReceive=null;
  pending=false;
  section="Portfolio";
  dialog.close();
  closeOptions();
  dismissToast();
  for(const id of ["content","dialog","wallet","tools","nav"]) $("#"+id).replaceChildren();
  $("#app").hidden=true;
  $("#disconnected").hidden=false;
  $("#connectForm button").disabled=false;
  $("#error").textContent="Session ended.";
}
const reloadKey="gw-reload";
addEventListener("pagehide",()=>{
  if(reloadCode){
    try{
      sessionStorage.setItem(reloadKey,reloadCode);
    }catch{
      return disconnect();
    }
  }
  disconnect(4001);
});
$("#connectForm").onsubmit=e=>{
  e.preventDefault();
  connect();
};
function connect(code){
  if(socket) return;
  $("#connectForm button").disabled=true;
  $("#error").textContent="";
  socket=new WebSocket((location.protocol==="https:"?"wss://":"ws://")+location.host+"/session");
  socket.binaryType="arraybuffer";
  const resuming=!!code;
  socket.onopen=()=>{
    socket.send(code ? new TextEncoder().encode(code) : "connect");
    code=null;
  };
  socket.onclose=()=>{
    if(view) return disconnect();
    socket=reloadCode=null;
    $("#disconnected").hidden=false;
    $("#connectForm button").disabled=false;
    $("#error").textContent=resuming?"Session expired. Connect again.":"Could not connect. Check the server and close any other active session, then retry.";
    $("#connectForm button").focus();
  };
  socket.onmessage=e=>{
    if(e.data instanceof ArrayBuffer){
      reloadCode=new TextDecoder().decode(e.data);
      return;
    }
    const frame=JSON.parse(e.data);
    const previous=view;
    const submitted=frame.accepted===true;
    const retry=frame.accepted===false && pendingReceive;
    if(frame.accepted!=null){
      pending=false;
      pendingReceive=null;
    }
    revision=frame.revision;
    view=frame.view;
    if(frame.accepted===false){
      const matches=h=>h.id===retry.asset && h.address===retry.address;
      if(retry && view.page===previous?.page && view.wallet===previous.wallet){
        const index=view.page==="receive" && view.cards.some(matches)?view.index:view.assets?.findIndex(a=>a.holdings.some(matches));
        if(index>=0)return act("receive",index,retry,false);
      }
      toast("Wallet data changed. Review the latest details and try again.");
    }
    $("#disconnected").hidden=true;
    $("#app").hidden=false;
    if(!submitted && previous?.page===view.page && document.activeElement?.closest("form") && !["review","reviewMessage","history"].includes(view.page) && (view.page!=="swap" || (view.input && previous.input))) return;
    render(previous,submitted,frame.values);
    if(dialog.open && !pending && !view.loading){
      $("#hashImport")?.dispatchEvent(new CustomEvent("lookup",{detail:frame.accepted}));
    }
    if(view.page==="home" && view.status?.[1] && (submitted || !previous?.status?.[1] || view.status[0]!==previous.status[0])){
      toast(view.status[0]);
    }
    if((!previous && view.page==="unlock") || (view.page==="export" && (submitted || previous?.page!=="export"))){
      $('#content input[name="secret"]').focus();
    }
  };
}
function takeReloadCode(){
  let code;
  try{
    code=sessionStorage.getItem(reloadKey);
    sessionStorage.removeItem(reloadKey);
  }catch{return}
  if(performance.getEntriesByType("navigation")[0]?.type==="reload") return code;
}
function act(name,index=0,fields={},retryReceive=true){
  if(pending || !view || socket?.readyState!==WebSocket.OPEN) return;
  pending=true;
  if(name==="receive" && retryReceive)pendingReceive=fields;
  socket.send(JSON.stringify({name,index,fields,revision}));
}
const btn=(name,label,index=0,style="")=>'<button type="button" class="'+style+'" data-action="'+name+'" data-index="'+index+'">'+label+'</button>';
const backButton=btn("back",'←<span class="sr">Back</span>',0,"flat back");
const local=(name,label,index=-1,style="")=>'<button type="button" class="'+style+'" data-local="'+name+'" data-index="'+index+'">'+label+'</button>';
const choice=(label,detail="")=>'<span>'+esc(label)+'<small>'+esc(detail)+'</small></span><span>›</span>';
const failedIcons=new Map();
document.addEventListener("load",e=>{
  if(e.target.matches?.(".coin img"))e.target.classList.add("loaded");
},true);
document.addEventListener("error",e=>{
  if(e.target.matches?.(".coin img")){
    failedIcons.set(e.target.getAttribute("src"),Date.now()+60000);
    e.target.remove();
  }
},true);
function coin(symbol,url){
  const image=url && !(failedIcons.get(url)>Date.now())?'<img src="'+esc(url)+'" alt="" loading="lazy" referrerpolicy="no-referrer">':"";
  return '<span class="coin" aria-hidden="true" style="--h:'+([...symbol].reduce((a,c)=>a*7+c.codePointAt(0),0)%360)+'">'+esc(symbol.slice(0,2).toUpperCase())+image+'</span>';
}
const search=placeholder=>'<input type="search" class="search" aria-label="'+placeholder+'" placeholder="'+placeholder+'">';
const detail=value=>'<div class="detail">'+esc(value)+'</div>';
const details=lines=>(lines||[]).filter(Boolean).map(detail).join("");
const field=(name,label,value="",type="text",required=true)=>'<label>'+esc(label)+'<input autocomplete="off" spellcheck="false" autocapitalize="off" name="'+name+'" type="'+type+'" value="'+esc(value)+'" '+(required?"required":"")+'></label>';
const secret=label=>field("secret",label,"","password");
const select=(name,label,options,index=0)=>'<label>'+esc(label)+'<select name="'+name+'">'+options.map((o,i)=>'<option value="'+i+'" '+(i===index?"selected":"")+'>'+esc(o)+'</option>').join("")+'</select></label>';
const form=(name,fields,label,index=0)=>'<form autocomplete="off" data-submit="'+name+'" data-index="'+index+'">'+fields+'<button class="primary full">'+esc(label)+'</button></form>';
const review=(name,label)=>form(name,'<label class="check"><input type="checkbox" required name="reviewed" value="yes">I have checked the full details above.</label>',label);
const empty=text=>'<div class="empty">'+esc(text)+'</div>';
function quantity(amount) {
  const [whole,part=""]=amount.split(".");
  const digits=Math.max(6,part.search(/[1-9]/)+4);
  return part.length>digits?"≈ "+whole+"."+part.slice(0,digits):amount;
}
const money=value=>'<span class="end">'+esc(value)+'</span>';
const changeTone=amount=>amount?.startsWith("+")?"good":amount?.startsWith("-")?"loss":"";
function pnl(change,hidden,pending){
  if(hidden)return '<span class="pnl">••••</span>';
  if(!change)return '<span class="pnl">'+(pending?"Updating…":"Unavailable")+'</span>';
  return '<span class="pnl '+changeTone(change.amount)+'">'+esc(change.amount)+' ('+esc(change.percent)+')</span>';
}
function assetMetric(value,change,hidden){
  if(hidden)return "••••";
  return esc(value)+' <span class="'+changeTone(change)+'">('+esc(change??"—")+')</span>';
}
function assetRow(a,i,hidden){
  const pricing=a.priceStatus==="pending";
  const fetching=a.balanceStatus==="pending";
  const status=pricing?'<span class="fetch">Pricing</span>':a.priceStatus==="failed"?'<span class="loss">Price failed</span>':"";
  const units=hidden?"••••":a.amount!=null?quantity(a.amount):fetching?"Fetching…":a.balanceStatus==="failed"?"Balance failed":"—";
  const open=i==null?'<div class="asset" data-row data-name="Hyperliquid DeFi">':'<button class="asset" data-row data-local="asset" data-index="'+i+'">';
  return open+
    '<span class="ticker">'+coin(a.symbol,a.icon)+'<span>'+esc(a.symbol)+(a.pinned?' ★':'')+'<small class="desktop">'+esc(a.name)+'</small></span>'+status+'</span>'+
    '<span class="units end" title="'+esc(a.amount)+'">'+esc(units)+'</span>'+
    '<b class="value end">'+assetMetric(a.value,a.change?.amount,hidden)+'</b>'+
    '<span class="pnl">'+assetMetric(a.price,a.change?.percent,hidden)+'</span>'+(i==null?'</div>':'</button>');
}
function assetGroup(title,rows,detail=""){
  if(!rows.length)return "";
  return '<div class="asset-group"><h2>'+title+detail+'</h2>'+
    '<div class="columns desktop"><span>Asset</span><span class="end">Units</span><span class="end">Value / Price (24h P&L)</span></div>'+
    rows.join("")+'</div>';
}
function defiGroup(v){
  const {tokens,subtotal,partial,pending}=v.defi;
  const status=pending?"Updating…":partial?subtotal?"Partial":"Balance value unavailable":"";
  if(!tokens.length)return status?'<p class="defi-status" data-row>Hyperliquid DeFi · '+status+'</p>':"";
  const detail=[subtotal,status].filter(Boolean).map(esc).join(" · ");
  return assetGroup("Hyperliquid DeFi",tokens.map(a=>assetRow(a,null,v.hidden)),'<small>'+detail+'</small>');
}
function portfolio(v){
  const actions=["Send","Receive","Swap"].filter(a=>a==="Receive"||!v.watch).map(a=>local(a,icon(a)+a)).join("");
  const groups=[[],[]];
  v.assets.forEach((a,i)=>groups[a.native?0:1].push(assetRow(a,i,v.hidden)));
  const sections=assetGroup("Native Assets",groups[0])+assetGroup("Contract Tokens",groups[1])+defiGroup(v);
  const pending=v.defi.pending || v.assets.some(a=>a.priceStatus==="pending" || a.balanceStatus==="pending");
  return '<section class="hero" aria-label="Portfolio"><svg class="waves" viewBox="0 0 440 410">'+waves+'</svg><div class="inline"><span class="muted">Total balance</span>'+
    btn("visibility",icon("Hide")+'<span class="sr">Toggle balances</span>',0,"flat")+btn("currency",esc(v.currency),0,"flat")+
    btn("refresh",icon("Refresh")+'<span class="sr">Refresh portfolio</span>',0,"flat refresh"+(pending?" updating":""))+'</div>'+
    '<div class="summary"><div class="amount">'+esc(v.total)+'</div><div class="change"><small>24h change</small>'+pnl(v.change,v.hidden,pending)+'</div></div>'+
    '<div class="actions">'+actions+'</div></section>'+
    '<section class="card assets">'+search("Search assets")+sections+
    empty(sections?"No matching assets.":"No assets in this wallet.")+'</section>';
}
function walletIcon(name,image){
  if(image)return '<img class="wallet-icon" alt="" src="'+esc(image)+'">';

  const hue=[...name].reduce((n,c)=>(n*31+c.codePointAt(0))%360,0);
  return '<span class="wallet-icon" aria-hidden="true" style="--h:'+hue+'">'+
    '<svg viewBox="0 0 32 32" fill="white"><path opacity=".65" d="M5 10q0-2 3-3l13-4q2-.5 2 2v4H8q-2 0-3 1"/>'+
    '<path d="M5 14q0-3 3-3h16q3 0 3 3v1h-5a4 4 0 0 0 0 8h5v1q0 3-3 3H8q-3 0-3-3Z"/>'+
    '<path opacity=".8" d="M22 16.5h6v5h-6a2.5 2.5 0 0 1 0-5" /><circle cx="22.5" cy="19" r="1" fill="currentColor"/></svg></span>';
}
function walletPicker(v){
  const active=v.wallets.find(w=>w.active);
  const label=active?.name||"Select wallet";
  return '<details id="walletSelect"><summary><span class="sr">Switch wallet</span>'+walletIcon(label,active?.icon)+
    '<span class="wallet-name">'+esc(label)+'</span>'+icon("Chevron")+'</summary>'+
    '<div class="wallet-options">'+v.wallets.map((w,i)=>
      '<button data-action="wallet" data-index="'+i+'" aria-current="'+w.active+'">'+walletIcon(w.name,w.icon)+
      '<span class="wallet-name">'+esc(w.name)+'<small>'+esc(w.kind)+'</small></span>'+(w.active?icon("Check"):"")+'</button>'
    ).join("")+'</div></details>';
}
function walletCard(w,i){
  const tool=(name,label)=>icon(name)+'<span class="sr">'+label+' '+esc(w.name)+'</span>';
  return '<article class="wallet-card'+(w.active?' current':'')+'" data-position="'+i+'">'+
    local("order",tool("Grip","Reorder"),i,"grip flat")+
    btn("wallet",walletIcon(w.name,w.icon)+'<span class="wallet-name">'+esc(w.name)+'<small>'+esc(w.kind)+(w.active?' · Active':'')+'</small></span>',i,"wallet-select")+
    btn("rename",tool("Edit","Edit"),i,"flat")+btn("deleteWallet",tool("Trash","Delete"),i,"flat danger")+
    local("walletActions",tool("More","Actions for"),i,"flat more-actions")+'</article>';
}
function walletActions(index){
  const w=view.wallets[index];
  const labels={exportSeed:"Export seed phrase",exportKey:"Export private key",signText:"Sign message",verifyText:"Verify message",moveWallet:"Move to group"};
  popup(w.name,[...w.actions,"moveWallet"].map(name=>btn(name,choice(labels[name]),index,"choice")).join(""));
}
function walletEditor(v){
  return form("editWallet",'<input type="hidden" name="wallet" value="'+esc(v.id)+'">'+
    '<div class="icon-editor"><div id="iconPreview">'+walletIcon(v.name,v.icon)+'</div>'+
    '<div id="crop" hidden><canvas width="320" height="320" tabindex="0" aria-label="Move image with arrow keys"></canvas>'+
    '<small>Drag to position your image</small><label>Zoom<input type="range" min="1" max="5" step=".01" value="1"></label></div>'+
    '<input type="file" hidden accept="image/jpeg,image/png,image/webp">'+
    '<div class="actions"><button type="button" id="changeIcon">Change icon</button>'+
    '<button type="button" id="resetIcon" class="flat" '+(v.icon?"":"disabled")+'>Reset icon</button></div></div>'+
    field("name","Wallet name",v.name),"Save");
}
let cropImage;
function setupWalletEditor(f){
  const picker=f.querySelector('[type="file"]');
  const crop=$("#crop"), preview=$("#iconPreview"), reset=$("#resetIcon");
  const canvas=crop.querySelector("canvas"), zoom=crop.querySelector("input");
  const save=f.querySelector(".primary");
  let x,y,side,drag,cleared=false;
  function draw(){
    side=Math.min(cropImage.width,cropImage.height)/zoom.value;
    x=Math.max(side/2,Math.min(x,cropImage.width-side/2));
    y=Math.max(side/2,Math.min(y,cropImage.height-side/2));
    const ctx=canvas.getContext("2d");
    ctx.clearRect(0,0,canvas.width,canvas.height);
    ctx.drawImage(cropImage,x-side/2,y-side/2,side,side,0,0,canvas.width,canvas.height);
  }
  $("#changeIcon").onclick=()=>picker.click();
  picker.onchange=async()=>{
    const file=picker.files[0];
    picker.value="";
    if(!file)return;
    if(!picker.accept.split(",").includes(file.type)||file.size>10*1024*1024)return toast("Choose a PNG, JPEG or WebP image up to 10 MB.");
    save.disabled=reset.disabled=$("#changeIcon").disabled=true;
    try{
      const image=await createImageBitmap(file);
      if(!f.isConnected)return image.close();
      cropImage?.close();
      cropImage=image;
      zoom.value=1;
      x=image.width/2;
      y=image.height/2;
      draw();
      crop.hidden=false;
      preview.hidden=true;
      canvas.focus();
    }catch{
      toast("Could not read this image.");
    }finally{
      if(f.isConnected){
        save.disabled=$("#changeIcon").disabled=false;
        reset.disabled=!cropImage && (cleared || !view.icon);
      }
    }
  };
  reset.onclick=()=>{
    cropImage?.close();
    cropImage=null;
    cleared=crop.hidden=reset.disabled=true;
    preview.hidden=false;
    preview.innerHTML=walletIcon(f.elements.name.value);
  };
  zoom.oninput=draw;
  canvas.onpointerdown=e=>{
    if(!e.isPrimary)return;
    canvas.setPointerCapture(e.pointerId);
    drag=e;
  };
  canvas.onlostpointercapture=()=>drag=null;
  canvas.onpointermove=e=>{
    if(drag?.pointerId!==e.pointerId)return;
    const scale=side/canvas.getBoundingClientRect().width;
    x+=(drag.clientX-e.clientX)*scale;
    y+=(drag.clientY-e.clientY)*scale;
    drag=e;
    draw();
  };
  canvas.onkeydown=e=>{
    const move={ArrowLeft:[1,0],ArrowRight:[-1,0],ArrowUp:[0,1],ArrowDown:[0,-1]}[e.key];
    if(!move)return;
    e.preventDefault();
    x+=move[0]*side/40;
    y+=move[1]*side/40;
    draw();
  };
  f.onformdata=e=>{
    if(cropImage){
      const output=document.createElement("canvas");
      output.width=output.height=64;
      const context=output.getContext("2d");
      context.drawImage(canvas,0,0,64,64);
      e.formData.set("pixels",btoa(String.fromCharCode(...context.getImageData(0,0,64,64).data)));
    }else if(cleared)e.formData.set("reset","yes");
  };
}
function dashboard(v){
  if(section==="Portfolio") return portfolio(v);
  if(section==="Wallets") return '<div class="actions wallet-tools">'+btn("groups","Groups")+btn("addWallet",icon("Add")+"Add wallet",0,"primary")+'</div>'+
    '<div class="wallet-list">'+v.wallets.map(walletCard).join("")+'</div>';
  if(section==="Statistics"){
    const {group,status}=v.statistics;
    const assets=v.statistics.assets.sort((a,b)=>b.usd-a.usd);
    const loading=status==="pending";
    const scope=esc(group)+" · "+v.wallets.length+(v.wallets.length===1?" wallet":" wallets");
    const state=loading?" · Updating…":status==="failed"?" · Partial data":"";
    const sum=assets.reduce((n,a)=>n+a.usd,0);
    const defi=defiGroup(v);
    return '<section class="card"><div class="inline"><div class="grow"><small>'+scope+state+'</small><h2>'+esc(v.total)+'</h2></div>'+
      btn("visibility",icon("Hide")+'<span class="sr">Toggle balances</span>',0,"flat")+
      btn("refreshStatistics",icon("Refresh")+'<span class="sr">Refresh group balances</span>',0,"flat refresh"+(loading?" updating":""))+'</div>'+
      '<p>Asset allocation'+(defi?" · Excludes the DeFi table":"")+'</p>'+
      (assets.map(a=>'<div class="inline">'+coin(a.symbol,a.icon)+'<b class="grow">'+esc(a.symbol)+'</b>'+money(a.value)+
      '<span class="tag">'+(100*a.usd/sum).toFixed(2)+'%</span></div><div class="bar"><div style="width:'+100*a.usd/sum+'%"></div></div>').join("")||
      empty(v.hidden?"Show balances to see your allocation.":loading?"Fetching group balances…":"No priced balances available yet."))+'</section>'+(defi?'<section class="card assets">'+defi+'</section>':"");
  }
  const contacts=section==="Contacts";
  const rows=contacts?v.contacts.map((c,i)=>'<div class="row" data-row>'+coin(c.name)+'<div class="grow"><b>'+esc(c.name)+'</b><small>'+esc(c.network)+' · '+esc(c.address)+'</small></div>'+
    btn("editContact","Edit",i)+btn("removeContact","Remove",i,"danger flat")+'</div>'):
    v.nodes.map((n,i)=>'<div class="row" data-row>'+coin(n.network,n.icon)+'<div class="grow"><b>'+esc(n.network)+'</b><small>'+esc(n.explorer)+'</small></div>'+btn("nodes",n.count+" RPCs",i)+'</div>');
  return '<section class="card"><div class="heading directory">'+search("Search "+section.toLowerCase())+
    (contacts?btn("contact",icon("Add")+"New contact",0,"primary"):"")+'</div>'+(rows.join("")||empty("Nothing here yet."))+'</section>';
}
function accountLabel(symbol,h){
  const title=symbol+" ("+h.network+(h.kind?" - "+h.kind:"")+")";
  return '<b>'+esc(title)+'</b><small>'+esc(h.address||"Enter an address")+'</small>';
}
function popup(title,body){
  dialog.innerHTML='<div class="heading"><h2 id="dialogTitle">'+esc(title)+'</h2>'+local("close",icon("Close")+'<span class="sr">Close</span>',0,"flat")+'</div>'+body;
  if(!dialog.open)dialog.showModal();
  dialog.scrollTop=0;
}
function choose(intent,index){
  if(intent==="asset"){
    const h=view.assets[index].holdings[0];
    return act("receive",index,{address:h.address,asset:h.id});
  }
  const options=view.assets.map((asset,i)=>asset.holdings.filter(h=>intent!=="Swap"||h.swap).map(h=>{
    const token=h.token?'<small>Token ID · '+esc(h.token)+'</small>':"";
    return '<div data-row data-name="'+esc(asset.name)+'">'+holdingButton(intent,i,h,accountLabel(asset.symbol,h)+token)+'</div>';
  }).join("")).join("");
  popup(intent,search("Search assets or addresses")+(options||empty("No eligible assets in this wallet.")));
}
function holdingButton(intent,index,h,content){
  return '<button class="'+(content?"holding-choice":"")+'" data-holding="'+intent.toLowerCase()+'" data-index="'+index+'" data-address="'+esc(h.address)+'" data-asset="'+esc(h.id)+'">'+(content||icon(intent)+intent)+'</button>';
}
function explorerLink(url){
  return url?'<a class="explorer" href="'+esc(url)+'" target="_blank" rel="noopener noreferrer">View on '+esc(new URL(url).hostname)+' ↗</a>':"";
}
function receive(v){
  const h=v.cards[v.selected];
  const label=c=>esc(c.network)+(c.kind?" · "+esc(c.kind):"");
  const cards=v.cards.length>1?'<div class="receive-options" role="group" aria-label="Receiving accounts">'+v.cards.map((c,i)=>
    '<button data-holding="receive" data-index="'+v.index+'" data-address="'+esc(c.address)+'" data-asset="'+esc(c.id)+'" aria-pressed="'+(v.selected===i)+'">'+
    label(c)+'</button>').join("")+'</div>':"";
  const progress=(status,text)=>status==="pending"?'<span class="fetch">'+text+'</span>':status==="failed"?'<span class="loss">Failed</span>':"";
  const balancePart=(name,amount,fiat,status)=>{
    const units=v.hidden?"••••":amount==null?"—":esc(amount)+" "+esc(v.symbol);
    return '<div data-balance="'+esc(name)+'"><dt class="inline">'+esc(name)+progress(status,"Fetching")+'</dt>'+
      '<dd>'+units+'<small>'+(v.hidden?"••••":esc(fiat??"—"))+'</small></dd></div>';
  };
  const actions=(v.send?holdingButton("Send",v.index,h):"")+(v.swap?holdingButton("Swap",v.index,h):"");
  return '<div class="receive-title">'+backButton+coin(v.symbol,v.icon)+'<h2>Receive '+esc(v.symbol)+'</h2>'+
    '<button type="button" class="flat" data-action="history" title="Transaction history" aria-label="Transaction history">'+icon("History")+'</button>'+
    btn("pin",v.pinned?'★<span class="sr">Unpin</span>':'☆<span class="sr">Pin</span>',v.index,"flat")+'</div>'+
    cards+'<div class="receive-network">Only send '+esc(h.token?v.name:v.symbol)+' on <strong>'+label(h)+'</strong></div>'+
    (h.token?'<small class="token-id">Token ID · '+esc(h.token)+'</small>':"")+qr(v.qr)+
    '<div class="receive-address"><code>'+esc(v.address)+'</code>'+local("copy",icon("Copy")+'<span class="sr">Copy address</span>',0,"primary")+'</div>'+
    (actions?'<div class="actions">'+actions+'</div>':"")+
    '<div class="receive-balance"><div class="inline"><small>Price · 24h</small>'+progress(v.priceStatus,"Pricing")+'<span>'+esc(v.price)+'</span></div>'+
    '<dl>'+balancePart("Balance",h.amount,h.value,h.status)+v.breakdown.map(part=>balancePart(...part)).join("")+'</dl></div>'+
    explorerLink(v.explorer)+
    (v.account.length?'<details class="account-info"><summary>Account details</summary>'+details(v.account)+'</details>':"");
}

function openHashImport(v){
  const notice=v.hashNotice||"The provider receives each transaction hash.";
  popup("Import transactions",'<form id="hashImport" autocomplete="off">'+
    '<strong>'+esc(v.symbol)+' · '+esc(v.network)+'</strong><small>'+esc(v.address)+'</small>'+
    (v.token?'<small>Token ID · '+esc(v.token)+'</small>':"")+
    '<p>Enter one hash per field. '+esc(notice)+'</p><div class="hash-list"></div>'+
    '<small role="status"></small><button type="button" class="flat full" hidden>Clear completed hashes</button>'+
    '<button class="primary full" disabled>Fetch hashes</button></form>');
  const form=$("#hashImport");
  const list=form.querySelector(".hash-list");
  const button=form.querySelector(".primary");
  const clear=form.querySelector('[type="button"]');
  const status=form.querySelector('[role="status"]');
  function labelHashField(row,index){
    const number=index+1;
    const input=row.querySelector("input");
    const note=row.querySelector("small");
    note.id="hashError"+number;
    input.setAttribute("aria-label","Transaction hash "+number);
    input.setAttribute("aria-describedby",note.id);
  }
  function addField(){
    list.insertAdjacentHTML("beforeend",'<div class="hash-row">'+
      '<input placeholder="Transaction hash" spellcheck="false" autocapitalize="off">'+
      '<span class="hash-mark"></span><small class="error"></small></div>');
    labelHashField(list.lastElementChild,list.children.length-1);
  }
  function updateButtons(){
    button.disabled=![...list.querySelectorAll("input:enabled")].some(input=>input.value.trim());
    clear.hidden=!list.querySelector("input:disabled");
  }
  clear.onclick=()=>{
    for(const input of list.querySelectorAll("input:disabled"))input.parentElement.remove();
    [...list.children].forEach(labelHashField);
    status.textContent="";
    updateButtons();
    list.querySelector("input").focus();
  };
  addField();
  list.querySelector("input").focus();
  form.oninput=e=>{
    const input=e.target;
    const row=input.parentElement;
    input.removeAttribute("aria-invalid");
    row.querySelector(".hash-mark").replaceChildren();
    row.querySelector("small").textContent="";
    if(form.matches('[aria-busy="true"]'))return;
    status.textContent="";
    if(input.value.trim() && row===list.lastElementChild)addField();
    if(!input.value.trim() && row.nextElementSibling===list.lastElementChild && !list.lastElementChild.querySelector("input").value.trim()){
      list.lastElementChild.remove();
    }
    updateButtons();
  };
  form.onsubmit=e=>{
    e.preventDefault();
    if(button.disabled || pending)return;
    const groups=new Map();
    for(const input of list.querySelectorAll("input:enabled")){
      const hash=input.value.trim();
      if(!hash)continue;
      if(!groups.has(hash))groups.set(hash,[]);
      groups.get(hash).push(input);
    }
    const queue=groups.entries();
    let done=0, saved=0, existing=0;
    button.disabled=true;
    clear.hidden=true;
    form.setAttribute("aria-busy","true");
    button.textContent="Fetching…";
    for(const input of list.querySelectorAll("input"))input.readOnly=true;
    function next(){
      const item=queue.next();
      if(item.done){
        form.removeAttribute("aria-busy");
        for(const input of list.querySelectorAll("input"))input.readOnly=false;
        status.textContent=saved+" imported · "+existing+" already saved · "+(done-saved-existing)+" failed";
        button.textContent="Fetch hashes";
        updateButtons();
        return;
      }
      const [hash,inputs]=item.value;
      status.textContent="Checking "+(done+1)+" of "+groups.size+" · "+saved+" imported";
      for(const input of inputs){
        input.removeAttribute("aria-invalid");
        input.parentElement.querySelector("small").textContent="";
        input.parentElement.querySelector(".hash-mark").innerHTML='<span class="fetch"></span>';
      }
      form.addEventListener("lookup",event=>{
        const accepted=event.detail;
        const duplicate=accepted!==false && view.result?.alreadySaved;
        const success=accepted!==false && (duplicate || view.result?.matched>0);
        const message=accepted===false?"Wallet data changed. Try again.":view.error||"No matching transaction for this account and asset.";
        for(const input of inputs){
          const row=input.parentElement;
          const mark=row.querySelector(".hash-mark");
          if(success){
            input.disabled=true;
            mark.innerHTML=icon("Check");
            if(duplicate){
              row.classList.add("already-saved");
              const note=row.querySelector("small");
              note.className="";
              note.textContent="Already saved";
            }else{
              mark.insertAdjacentHTML("beforeend",'<span class="sr">Imported</span>');
            }
          }else{
            mark.innerHTML='<span class="error">'+icon("Close")+'</span>';
            input.readOnly=false;
            input.setAttribute("aria-invalid","true");
            row.querySelector("small").textContent=message;
          }
        }
        done++;
        if(duplicate)existing++;
        else if(success)saved++;
        next();
      },{once:true});
      act("addHistory",0,{hash});
    }
    next();
  };
}

function transactionHistory(v){
  const account='<div class="history-account"><strong>'+esc(v.symbol)+' · '+esc(v.network)+'</strong>'+
    '<small>Address</small><code>'+esc(v.address)+'</code>'+
    (v.token?'<small>Token ID</small><code>'+esc(v.token)+'</code>':"")+'</div>';
  let controls="";
  if(v.local){
    controls='<small>Local scan · '+esc(v.scan)+'</small><small>Net change includes change outputs and fees.</small>';
  }else if(v.loading){
    controls='<p class="fetch" role="status">Loading transactions…</p>';
  }else{
    const notices=v.notices.map(text=>'<small>'+esc(text)+'</small>').join("")||"<small>Fetch shares this address with the history provider.</small>";
    controls=notices+'<div class="actions">'+btn("fetchHistory",icon("Refresh")+"Fetch",0,"primary")+
      local("importHashes",icon("Add")+"Add by hash")+'</div>';
  }
  const result=v.result;
  if(result){
    const summary=[result.alreadySaved?"Already saved":result.matched?result.matched+" matched":"No matching transactions found"];
    if(result.skipped)summary.push(result.skipped+" unavailable or unrelated");
    if(result.archiveDenied)summary.push(result.archiveDenied+" denied archive access");
    controls+='<p role="status" class="'+(result.skipped||result.archiveDenied?"notice":"muted")+'">'+esc(summary.join(" · "))+'</p>';
  }
  const pageButton=(label,index)=>'<button type="button" data-action="historyPage" data-index="'+index+'"'+
    (index<0||index>=v.pageCount?" disabled":"")+'>'+label+'</button>';
  const pager=v.pageCount>1?'<div class="history-pages" role="group" aria-label="Transaction pages">'+
    pageButton("Previous",v.pageIndex-1)+'<span>Page '+(v.pageIndex+1)+' of '+v.pageCount+'</span>'+pageButton("Next",v.pageIndex+1)+'</div>':"";
  const states={pending:"Pending",confirmed:"Confirmed",inTransit:"In transit",failed:"Failed",reverted:"Reverted",refunded:"Refunded"};
  const rows=v.rows.map(row=>{
    const date=v.local?"Block "+row.height:new Date(row.timestamp*1000).toLocaleString();
    const status=v.local?"":states[row.state];
    const parties=v.local?"":'<small>From</small><code>'+esc(row.from)+'</code><small>To</small><code>'+esc(row.to)+'</code>';
    return '<details class="transaction"><summary><span>'+esc(v.local?"Net change":row.activity)+'<small>'+esc(date)+'</small></span>'+
      '<strong>'+esc(row.amount)+'<small>'+esc(status)+'</small></strong></summary>'+
      '<small>Transaction fee</small><span>'+esc(row.fee)+'</span><small>Transaction hash</small><code>'+esc(row.hash)+'</code>'+parties+'</details>';
  }).join("");
  return '<div class="history">'+account+controls+pager+(rows||(!v.error&&!result&&!v.loading?empty(v.local?"No transactions in scanned blocks":"No saved transactions"):""))+pager+'</div>';
}

function groupRow(name,index,active){
  const tool=(type,label)=>icon(type)+'<span class="sr">'+esc(label+" "+name)+'</span>';
  return '<div class="group-row'+(active?' current':'')+'" data-row>'+
    btn("pick",esc(name)+(active?icon("Check"):""),index,"flat grow")+
    btn("renameGroup",tool("Edit","Edit"),index,"flat")+
    btn("deleteGroup",tool("Trash","Delete"),index,"flat danger")+'</div>';
}
function wordGrid(words){
  return '<div class="words">'+words.map((word,i)=>'<span><i>'+(i+1)+'</i><b>'+esc(word)+'</b></span>').join("")+'</div>';
}
function exportPanel(v,values){
  const contents=values.map(([label,value],i)=>v.seed && i===0?wordGrid(value.split(/\s+/)):'<h3>'+esc(label)+'</h3>'+detail(value)).join("");
  const controls=v.seed?'<div class="actions seed-actions">'+
    btn(v.masked?"reveal":"hide",v.masked?"Show seed phrase":"Hide seed phrase")+
    '<button type="button" data-local="copySeed" '+(v.masked?"disabled":"")+'>'+icon("Copy")+'Copy</button></div>':"";
  return '<p class="notice">Keep this offline. Never share it or take a screenshot.'+(v.seed?' Clipboard history may retain copied words.':"")+'</p>'+
    (v.networks.length?detail("This key also controls accounts on "+v.networks.join(", ")):"")+
    controls+contents+btn("done","Done",0,"primary full");
}
function phraseEditor(v){
  return '<div class="phrase-tools"><strong>Word count</strong><button type="button" class="flat reveal">'+icon("Hide")+'Show all</button><button type="button" class="flat clear">Clear</button></div>'+
    '<div class="phrase-sizes" role="group" aria-label="Phrase length">'+v.sizes.map(n=>'<button type="button" aria-label="'+n+' words">'+n+'</button>').join("")+'</div>'+
    '<small>Paste your phrase or type one word per box.</small>'+
    '<div class="phrase-grid"></div><div class="phrase-feedback"><small class="error" role="alert"></small><small role="status"></small></div>';
}
function setupPhraseEditor(f,v){
  const dictionary=new Set(v.dictionary.split(" "));
  const grid=f.querySelector(".phrase-grid");
  const sizes=f.querySelectorAll(".phrase-sizes button");
  const reveal=f.querySelector(".reveal");
  const error=f.querySelector(".error");
  const progress=f.querySelector('[role="status"]');
  const inputs=[];
  let visible=false;
  function update(message=""){
    let count=0;
    const invalid=[];
    inputs.forEach((input,i)=>{
      const valid=dictionary.has(input.value);
      const bad=!!input.value && !valid && input!==document.activeElement;
      input.setAttribute("aria-invalid",String(bad));
      input.parentElement.classList.toggle("valid",valid);
      if(valid)count++;
      if(bad)invalid.push(i+1);
    });
    progress.textContent=count+" / "+inputs.length+" words";
    error.textContent=message || (invalid.length?"Check "+(invalid.length===1?"word ":"words ")+invalid.join(", "):"");
    f.querySelector(".primary").disabled=!!message || count!==inputs.length;
  }
  function show(all){
    visible=all;
    reveal.innerHTML=icon("Hide")+(visible?"Hide all":"Show all");
    for(const input of inputs)input.type=visible?"text":"password";
  }
  function resize(n){
    while(inputs.length>n)inputs.pop().parentElement.remove();
    while(inputs.length<n){
      const i=inputs.length;
      const label=document.createElement("label");
      label.innerHTML='<span aria-hidden="true">'+(i+1)+'</span><input required aria-label="Word '+(i+1)+'" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false" type="'+(visible?"text":"password")+'">';
      const input=label.querySelector("input");
      input.onfocus=()=>{input.type="text";};
      input.onblur=()=>{
        if(!visible)input.type="password";
        if(!dictionary.has(input.value))update();
      };
      input.onkeydown=e=>{
        if(e.isComposing)return;
        if(e.key===" " || e.key==="Enter"){
          e.preventDefault();
          if(input.value)(inputs[i+1]||f.elements.extra).focus();
        }else if(e.key==="Backspace" && !input.value && i){
          e.preventDefault();
          inputs[i-1].focus();
        }
      };
      input.onpaste=e=>{
        e.preventDefault();
        const text=e.clipboardData.getData("text/plain").trim();
        if(text)insert(text,i);
      };
      input.oninput=e=>{
        if(e.isComposing)return;
        const text=input.value;
        if(/\s/.test(text.trim())){
          input.value="";
          insert(text.trim(),i);
        }else{
          input.value=text.trim().toLowerCase();
          if(input.value && /\s$/.test(text))inputs[i+1]?.focus();
          update();
        }
      };
      inputs.push(input);
      grid.append(label);
    }
    sizes.forEach(button=>button.setAttribute("aria-pressed",String(Number(button.textContent)===n)));
    update();
  }
  function insert(text,start){
    const words=text.toLowerCase().split(/\s+/);
    if(words.length>=v.sizes[0]){
      if(!v.sizes.includes(words.length))return update("Unsupported phrase length. Check the word count.");
      start=0;
      resize(words.length);
    }else if(start+words.length>inputs.length)return update("Not enough boxes. Choose a longer phrase.");
    words.forEach((word,i)=>inputs[start+i].value=word);
    const next=inputs[start+words.length];
    if(next)next.focus();
    else document.activeElement.blur();
    update();
  }
  sizes.forEach(button=>button.onclick=()=>{
    const n=Number(button.textContent);
    if(inputs.slice(n).some(input=>input.value))return update("Clear the extra words first.");
    resize(n);
  });
  reveal.onclick=()=>show(!visible);
  f.querySelector(".clear").onclick=()=>{
    for(const input of inputs)input.value="";
    show(false);
    update();
    inputs[0].focus();
  };
  f.onformdata=e=>{
    e.formData.set("secret",inputs.map(input=>input.value).join(" "));
    show(false);
  };
  resize(v.size);
  if(v.error)update(v.error);
}
document.addEventListener("visibilitychange",()=>{
  if(document.hidden){
    const f=$('form[data-submit="import"]');
    f?.querySelector(".phrase-grid input:focus")?.blur();
    if(f?.querySelector(".phrase-grid input[type=text]"))f.querySelector(".reveal").click();
  }
});
function screen(v,values){
  const name=()=>field("name","Wallet name",v.name);
  const network=()=>select("index","Network",v.networks,v.index);
  const extra=()=>field("extra","BIP-39 passphrase (optional)","","password",false);
  switch(v.page){
    case "welcome":return ["Add a wallet",'<p>Choose how you want to get started.</p>'+
      [["Create wallet","Generate a new recovery phrase"],["Import recovery phrase","Restore a multichain wallet"],["Import private key","Access a single network"],["Watch an address","View balances without a private key"],...(v.derive?[["Derive wallet",v.derive]]:[])].map(([label,hint],i)=>btn("start",choice(label,hint),i,"choice")).join("")];
    case "create":return ["Create wallet",form("generate",name()+'<label>Recovery phrase length<select name="size">'+v.sizes.map(n=>'<option value="'+n+'">'+n+' words</option>').join("")+'</select></label>',"Generate recovery phrase")];
    case "phrase":return ["Back up your wallet",'<p class="notice">Write down these words in order and store them privately. Anyone with them can access your funds. Do not take screenshots.</p>'+
      wordGrid(v.words)+btn("saved","I wrote them down",0,"primary full")];
    case "backup":return ["Check your backup",form("verify",secret("Word "+v.position),"Verify word")];
    case "extra":return ["BIP-39 passphrase",'<p>This optional passphrase changes your wallet addresses. Back it up separately if you set one.</p>'+form("extra",field("secret","Passphrase (optional)","","password",false),"Continue")];
    case "import":return ["Import recovery phrase",form("import",'<fieldset>'+name()+phraseEditor(v)+extra()+'</fieldset>',"Review addresses")];
    case "preview":return ["Verify your addresses",'<p>Check these against your previous wallet.</p>'+details(v.addresses)+btn("accept","Confirm addresses",0,"primary full")];
    case "key":case "watch":return [v.page==="watch"?"Watch an address":"Import private key",form("key",name()+network()+(v.page==="watch"?field("secret","Public address"):secret("Private key")+field("second","Stake or view key (if needed)","","password",false)+field("height","Monero restore height","","text",false)),"Continue")];
    case "derive":return ["Derive wallet",form("derive",name(),"Derive wallet")];
    case "password":return [v.new?"Protect your wallet":"Verify wallet password",form("password",secret("Wallet password")+(v.new?field("confirm","Repeat password","","password"):""),"Continue")];
    case "unlock":return [v.signing?"Unlock to sign":"Unlock wallet",form("unlock",secret("Wallet password"),v.signing?"Unlock and submit":"Unlock")+btn("back",v.signing?"Cancel":"Browse locked",0,"full")];
    case "scanning":return ["Discovering accounts",'<p>'+esc(v.counts?.[0])+' of '+esc(v.counts?.[1])+' networks checked · '+esc(v.counts?.[2])+' found · '+esc(v.counts?.[3])+' failed</p>'+btn("continue","Open portfolio",0,"primary full")];
    case "receive":return ["",receive(v)];
    case "history":return ["Transaction history",transactionHistory(v)];
    case "send":return ["Send "+v.symbol,'<p>'+esc(v.network)+' · '+esc(v.balance)+'</p><small>From</small>'+detail(v.from)+form("prepare",
      (v.recipients.length?'<label>Saved recipients<select id="recipients"><option value="">Enter manually</option>'+v.recipients.map(([n,a],i)=>'<option value="'+i+'">'+esc(n)+" · "+esc(a)+'</option>').join("")+'</select></label>':"")+
      field("recipient","Recipient address",v.recipient)+field("amount","Amount in "+v.symbol,v.amount)+'<label class="check"><input type="checkbox" name="maximum" value="yes">Send maximum available</label>'+field("memo","Memo or tag",v.memo,"text",false)+
      '<label>Network priority<select name="priority"><option value="normal">Normal</option><option value="fast">Fast</option></select></label>',"Review transfer")];
    case "review":return [v.title,details(v.details)+review("sign","Confirm and send")];
    case "result":return [v.title,details(v.details)+explorerLink(v.explorer)+btn("back","Done",0,"full primary")];
    case "waiting":return [v.title,"<p>Please wait for the network response.</p>"];
    case "editWallet":return ["Edit wallet",walletEditor(v)];
    case "rename":return ["Set name",form("rename",field("name","Name",v.name),"Save")];
    case "export":return [v.seed?"Export seed phrase":"Export private key",details(v.details)+
      '<p class="notice">Anyone with this secret can spend your funds. Only reveal it on a trusted device in private.</p>'+
      form("export",secret("Wallet password")+'<label class="check"><input type="checkbox" required name="reviewed" value="yes">I understand the risk of revealing this secret.</label>',v.seed?"Verify password":"Reveal private key")];
    case "reveal":return [v.name,exportPanel(v,values)];
    case "deleteWallet":return ["Delete "+v.name+"?",detail(v.id)+'<p class="notice">This removes the wallet and its local data. Make sure you have a backup before deleting.</p>'+
      form("confirmDeleteWallet",'<input type="hidden" name="wallet" value="'+esc(v.id)+'">'+(v.hasKey?secret("Wallet password"):"")+
        '<label class="check"><input type="checkbox" name="reviewed" value="yes" required>I understand this cannot be undone.</label>',"Delete wallet")];
    case "changePassword":return ["Change Password",form("changePassword",field("current","Current password","","password")+secret("New password")+field("confirm","Confirm new password","","password"),"Change password")];
    case "message":return ["Sign message",details(v.details)+detail(v.hint||"Only sign messages you understand.")+form("message",'<label>Message<textarea name="message" required>'+esc(v.message)+'</textarea></label>',"Review message")];
    case "reviewMessage":return ["Review message",details(v.details)+"<small>Exact message, escaped</small>"+detail('"'+v.message+'"')+(v.pending?"Checking signing permission…":review("signMessage","Sign message"))];
    case "verifyMessage":return ["Verify message",details([v.title,v.format])+form("verifyMessage",field("address","Address",v.address)+'<label>Message<textarea name="message" required>'+esc(v.message)+'</textarea></label>'+field("signature","Signature",v.signature),"Verify")+(v.result?detail(v.result):"")];
    case "manageNetworks":return ["Manage networks",search("Search networks")+
      v.networks.map((n,i)=>'<button type="button" class="network-option" data-row data-action="pick" data-index="'+i+'" role="checkbox" aria-checked="'+n.enabled+'">'+
        coin(n.symbol,n.icon)+'<span class="grow">'+esc(n.name)+'<small>'+esc(n.symbol)+' · '+esc(n.id)+'</small></span>'+
        '<span class="network-check">'+icon("Check")+'</span></button>').join("")];
    case "pick":
      if(v.accounts)return [v.title,search("Search networks or addresses")+v.accounts.map((a,i)=>'<div data-row>'+btn("pick",accountLabel(a.symbol,a),i,"holding-choice")+'</div>').join("")];
      return [v.title,(v.groups?btn("newGroup","New group",0,"full"):"")+search("Search options")+v.choices.map((o,i)=>v.groups?groupRow(o,i,i===v.active):'<div data-row>'+btn("pick",choice(o),i,"choice")+'</div>').join("")];
    case "contact":return ["Contact details",form("save",field("name","Name",v.name)+field("description","Description",v.description,"text",false)+network()+field("address","Address",v.address)+field("memo","Memo or tag",v.memo,"text",false),"Save contact")];
    case "remove":return ["Remove address?",detail(v.name)+btn("remove","Remove address",0,"danger full")];
    case "token":return ["Token",form("token",network()+field("address","Token address"),"Add token")];
    case "monero":return ["Monero setup",form("monero",field("height","Restore height or date",v.restore),"Continue")];
    case "swap":return [v.title,(v.input?v.fields.map(([i,label,value])=>i===1||i===5?form("swapField",field("amount",i===5?"Slippage (%)":label,value,"text",i!==5),"Update "+label,i):btn("swapField",choice(label,value),i,"choice")).join(""):"")+
      (v.address?detail(v.address):"")+details(v.details)+(v.input?btn("swapField","Review swap",6,"primary full"):v.confirm?review("confirmSwap",v.confirm):"")];
    case "nodes":return [v.title,"<h3>RPC endpoints</h3>"+v.options.map((o,i)=>btn("rpc",choice(o,i===v.active?"Active":"Select RPC"),i,"choice")).join("")+
      btn("addRpc","Add endpoint",0,"full")+ "<h3>Block explorers</h3>"+v.explorers.map((o,i)=>btn("explorer",choice(o,o===v.explorer?"Active":"Select explorer"),i,"choice")).join("")];
    case "addRpc":return ["Add RPC endpoint",form("saveRpc",field("url","Custom RPC URL","","url"),"Add and select")];
    default:return ["Unavailable","<p>Return to the wallet to choose another action.</p>"];
  }
}
function qr(bits){
  if(!bits) return "";
  const width=Math.sqrt(bits.length);
  const path=bits.map((on,i)=>on?"M"+i%width+" "+Math.floor(i/width)+"h1v1h-1Z":"").join("");
  return '<svg class="qr" viewBox="-4 -4 '+(width+8)+' '+(width+8)+'" shape-rendering="crispEdges" aria-label="Address QR code"><path d="'+path+'"/></svg>';
}
function render(previous,submitted,values){
  const v=view;
  const draft=$('form[data-submit="import"]');
  if(draft && v.page==="import"){
    draft.querySelector("fieldset").disabled=pending;
    if(submitted && v.error){
      const error=draft.querySelector(".error");
      error.textContent=v.error;
      error.scrollIntoView({block:"nearest"});
    }
    return;
  }
  draft?.reset();
  if(!submitted && v.page==="editWallet" && previous?.page===v.page && v.id===previous.id)return;
  cropImage?.close();
  cropImage=null;
  const home=v.page==="home";
  if(home && ["key","password","preview","derive","scanning"].includes(previous?.page))section="Portfolio";
  if(home && v.statistics)section="Statistics";
  else if(home && section==="Statistics")section="Portfolio";
  const sameWallets=home && previous?.page==="home" && JSON.stringify(previous.wallets)===JSON.stringify(v.wallets);
  const keepCards=sameWallets && section==="Wallets" && !submitted;
  const importing=dialog.open && $("#hashImport") && v.page==="history" && previous?.page==="history" &&
    ["wallet","address","network","token","symbol"].every(key=>previous[key]===v[key]);
  if(!importing && !keepCards && (submitted || !home || section==="Wallets"))dialog.close();
  if(!dialog.open)dialog.replaceChildren();
  $("#nav").innerHTML=["Wallets","Portfolio","Statistics","Contacts","Networks"].map(name=>'<button data-nav="'+name+'" class="'+(name===section?"selected":"")+'" '+(home?"":"disabled")+'>'+icon(name)+name+'</button>').join("");
  const wallet=$("#wallet");
  if(!home || !v.wallets.length)wallet.textContent=v.wallet||"";
  else if(!sameWallets)wallet.innerHTML=walletPicker(v);
  for(const item of document.querySelectorAll("#options [data-action]")){
    item.hidden=!home || (item.dataset.action==="changePassword"?!v.hasKeys:!v.wallet);
  }
  $("#tools").innerHTML=home&&!v.watch?btn(v.locked?"unlock":"lock",icon("Lock")+(v.locked?"Unlock":"Lock"),0,"flat"):"";
  const content=$("#content");
  const query=content.querySelector(".search");
  const focused=query && document.activeElement===query;
  const oldQuery=query?.value;
  if(home){
    if(!keepCards)content.innerHTML=dashboard(v);
  }else{
    const [title,body]=screen(v,values);
    const back=!["waiting","scanning","unlock","receive"].includes(v.page)&&(v.page!=="welcome"||v.existing);
    const scroll=content.querySelector(".receive-options")?.scrollLeft||0;
    const expanded=content.querySelector(".account-info")?.open;
    content.innerHTML='<section class="card flow'+(v.page==="receive"?" receive":"")+'">'+(back?backButton:"")+
      (title?'<h2>'+esc(title)+'</h2>':"")+(v.error && v.page!=="import"?'<p class="error" role="alert">'+esc(v.error)+'</p>':"")+
      (v.status?.[1]?'<p class="error">'+esc(v.status[0])+'</p>':"")+body+'</section>';
    const f=content.querySelector("form");
    updateConsentButton(f);
    if(v.page==="import")setupPhraseEditor(f,v);
    if(v.page==="editWallet")setupWalletEditor(f);
    if(v.page==="receive"){
      const cards=content.querySelector(".receive-options");
      if(cards){
        cards.scrollLeft=scroll;
        const active=cards.querySelector('[aria-pressed="true"]');
        if(active && (submitted || previous?.selected!==v.selected)){
          if(active.offsetLeft<scroll)cards.scrollLeft=active.offsetLeft;
          else if(active.offsetLeft+active.offsetWidth>scroll+cards.clientWidth)cards.scrollLeft=active.offsetLeft+active.offsetWidth-cards.clientWidth;
        }
      }
      const info=content.querySelector(".account-info");
      if(info && expanded)info.open=true;
    }
  }
  const next=content.querySelector(".search");
  if(next && previous?.page===v.page && oldQuery){
    next.value=oldQuery;
    filterRows(next);
    if(focused)next.focus();
  }
  if(previous?.page!==v.page) window.scrollTo(0,0);
  else if(v.page==="history" && previous.pageIndex!==v.pageIndex){
    content.querySelector(".history-pages")?.scrollIntoView({block:"start"});
  }
}
function filterRows(input){
  const query=input.value.trim().toLowerCase();
  for(const row of input.closest("dialog,section").querySelectorAll("[data-row]")){
    const asset=row.matches("button.asset")?view.assets[row.dataset.index]:null;
    row.hidden=asset?![asset.symbol,asset.name,...asset.holdings.flatMap(h=>[h.network,h.id,h.address])].some(text=>text.toLowerCase().includes(query)):
      !row.textContent.toLowerCase().includes(query) && !row.dataset.name?.toLowerCase().includes(query);
  }
}
function updateConsentButton(f){
  if(["export","confirmDeleteWallet"].includes(f?.dataset.submit)){
    f.querySelector(".primary").disabled=pending || !f.matches(":valid");
  }
}
document.addEventListener("input",e=>{
  if(e.target.matches(".search"))filterRows(e.target);
  updateConsentButton(e.target.form);
});
document.addEventListener("change",e=>{
  updateConsentButton(e.target.form);
  if(e.target.name==="maximum")e.target.form.elements.amount.disabled=e.target.checked;
  if(e.target.id==="recipients" && e.target.value!==""){
    const [,address,memo]=view.recipients[Number(e.target.value)];
    e.target.form.elements.recipient.value=address;
    e.target.form.elements.memo.value=memo||"";
  }
});
document.addEventListener("submit",e=>{
  const f=e.target;
  if(!f.dataset.submit) return;
  e.preventDefault();
  if(pending || f.querySelector(".primary")?.disabled)return;
  const fields=Object.fromEntries(new FormData(f));
  act(f.dataset.submit,Number(fields.index??f.dataset.index),fields);
  if(f.dataset.submit==="import"){
    f.querySelector("fieldset").disabled=pending;
    return;
  }
  for(const input of f.querySelectorAll('input[type="password"]'))input.value="";
  updateConsentButton(f);
});
document.addEventListener("pointerdown",e=>{
  const handle=e.target.closest(".grip");
  if(!handle || !e.isPrimary || e.button!==0 || pending)return;
  const cards=[...document.querySelectorAll(".wallet-card")];
  const from=Number(handle.dataset.index);
  let target=from;
  handle.setPointerCapture(e.pointerId);
  handle.onpointermove=event=>{
    if(Math.abs(event.clientY-e.clientY)<5 && target===from)return;
    cards[target].classList.remove("drop-before","drop-after");
    const next=cards.findIndex(card=>card.getBoundingClientRect().bottom>event.clientY);
    target=next<0?cards.length-1:next;
    cards[from].classList.toggle("dragging",target!==from);
    if(target!==from)cards[target].classList.add(target<from?"drop-before":"drop-after");
  };
  handle.onpointerup=()=>{
    if(target===from)return;
    handle.addEventListener("click",event=>event.stopPropagation(),{once:true});
    act("reorder",from,{target:String(target)});
  };
  handle.onlostpointercapture=()=>{
    cards[from].classList.remove("dragging");
    cards[target].classList.remove("drop-before","drop-after");
    handle.onpointerup=handle.onpointermove=handle.onlostpointercapture=null;
  };
});
document.addEventListener("click",async e=>{
  const button=e.target.closest("button");
  if(!button || button.disabled) return;
  const d=button.dataset;
  const index=Number(d.index||0);
  if(d.end!==undefined) return disconnect();
  if(d.nav){
    if(pending)return;
    window.scrollTo(0,0);
    if(d.nav==="Statistics")return act("statistics");
    section=d.nav;
    if(view.statistics)return act("portfolio");
    render(null,true);
  }else if(d.holding){
    const current=view.page==="home"?view.assets.findIndex(a=>a.holdings.some(h=>h.id===d.asset && h.address===d.address)):index;
    if(current<0){
      dialog.close();
      return toast("Account is no longer available.");
    }
    act(d.holding,current,{address:d.address,asset:d.asset});
  }else if(d.local==="importHashes"){
    if(!pending && view.page==="history" && !view.local && !view.loading)openHashImport(view);
  }else if(d.local==="order"){
    const positions=view.wallets.map((w,i)=>(i+1)+" · "+w.name);
    popup("Move "+view.wallets[index].name,form("reorder",select("target","Position",positions,index),"Move wallet",index));
  }else if(d.local==="copySeed" && view.page==="reveal" && view.seed && !view.masked){
    try{
      const words=[...document.querySelectorAll("#content .words b")].map(node=>node.textContent);
      await navigator.clipboard.writeText(words.join(" "));
      button.textContent="Copied";
      setTimeout(()=>{button.textContent="Copy"},1600);
    }catch{toast("Could not copy the seed phrase.");}
  }else if(d.local==="walletActions"){
    walletActions(index);
  }else if(d.action){
    if(d.action==="deleteGroup" && !confirm("Delete group “"+view.choices[index]+"”? Only empty groups can be deleted."))return;
    closeOptions();
    if(["wallet","continue","accept","key"].includes(d.action))section="Portfolio";
    act(d.action,index);
  }else if(d.local==="close")dialog.close();
  else if(d.local==="copy"){
    try{await navigator.clipboard.writeText(view.address);}
    catch{toast("Select the address and copy it manually.");}
  }else if(d.local) choose(d.local,index<0?undefined:index);
});

connect(takeReloadCode());
