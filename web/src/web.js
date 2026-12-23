"use strict";
const $ = selector => document.querySelector(selector);
const esc = value => String(value ?? "").replace(/[&<>"']/g, ch => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[ch]));
const paths = {
  Portfolio:"M3 5h18v15H3z M3 9h18 M15 12h6v5h-6z",
  Wallets:"M3 7l14-4v4 M3 7h18v14H3z M16 14h2",
  Statistics:"M4 20v-7h3v7z M11 20V4h3v16z M18 20V9h3v11z",
  Contacts:"M8 8a4 4 0 1 0 8 0a4 4 0 1 0-8 0M4 21v-2a5 5 0 0 1 5-5h6a5 5 0 0 1 5 5v2",
  Networks:"M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M2 12h20M12 2q-9 10 0 20q9-10 0-20",
  Send:"M5 19 19 5 M6 5h13v13",Receive:"M19 5 5 19M5 6v13h13",Swap:"M3 8h17l-4-4M21 16H4l4 4",
  Refresh:"M20 11a8 8 0 1 0-2 7M20 4v7h-7",Hide:"M2 12Q12-3 22 12Q12 27 2 12M9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0",
  Lock:"M5 10h14v11H5z M8 10V7a4 4 0 1 1 8 0v3",Add:"M12 4v16M4 12h16",Close:"M5 5l14 14M19 5 5 19"
};
const icon = name => '<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8"><path d="'+paths[name]+'"/></svg>';
const waves = Array.from({length:26},(_,i)=>'<ellipse cx="220" cy="205" rx="'+(94+i*4.6)+'" ry="'+(79+i*2.7)+'" transform="rotate('+i*5+' 220 205)" stroke="#b9aaff" stroke-opacity="'+(.56-i*.014)+'" stroke-width="1.2" fill="none"/>').join("");
$("#contour").innerHTML=waves;
const dialog=$("#dialog");
let socket, revision, view, pending=false, section="Portfolio", timer;
function toast(text) {
  const node=$("#toast");
  node.textContent=text;
  node.hidden=false;
  clearTimeout(timer);
  timer=setTimeout(()=>node.hidden=true,4600);
}
function disconnect(){
  if(socket){ socket.onclose=socket.onmessage=null; socket.close(); }
  socket=view=revision=null;
  pending=false;
  section="Portfolio";
  dialog.close();
  for(const id of ["content","dialog","wallet","tools","nav","toast"]) $("#"+id).replaceChildren();
  $("#toast").hidden=$("#app").hidden=true;
  $("#login").hidden=false;
  $("#loginForm").reset();
  $("#loginForm button").disabled=false;
  $("#error").textContent="Session ended. Start the server again to reconnect.";
}
addEventListener("pagehide",disconnect);
$("#loginForm").onsubmit=e=>{
  e.preventDefault();
  if(socket) return;
  $("#loginForm button").disabled=true;
  $("#error").textContent="";
  socket=new WebSocket("wss://"+location.host+"/session");
  socket.onopen=()=>{
    socket.send($("#password").value);
    $("#password").value="";
  };
  socket.onclose=()=>{
    if(view) return disconnect();
    socket=null;
    $("#password").value="";
    $("#loginForm button").disabled=false;
    $("#error").textContent="Could not sign in. Check the server and password, then retry.";
    $("#password").focus();
  };
  socket.onmessage=e=>{
    const frame=JSON.parse(e.data);
    const previous=view;
    const submitted=frame.accepted===true;
    if(frame.accepted!=null)pending=false;
    if(frame.accepted===false) toast("Wallet data changed. Review the latest details and try again.");
    revision=frame.revision;
    view=frame.view;
    $("#login").hidden=true;
    $("#app").hidden=false;
    if(!submitted && previous?.page===view.page && document.activeElement?.closest("form") && !["review","reviewMessage"].includes(view.page) && (view.page!=="swap" || (view.input && previous.input))) return;
    render(previous,submitted);
  };
};
function act(name,index=0,fields={}){
  if(pending || !view || socket?.readyState!==WebSocket.OPEN) return;
  pending=true;
  socket.send(JSON.stringify({name,index,fields,revision}));
}
const btn=(name,label,index=0,style="")=>'<button type="button" class="'+style+'" data-action="'+name+'" data-index="'+index+'">'+label+'</button>';
const local=(name,label,index=-1,style="")=>'<button type="button" class="'+style+'" data-local="'+name+'" data-index="'+index+'">'+label+'</button>';
const choice=(label,detail="")=>'<span>'+esc(label)+'<small>'+esc(detail)+'</small></span><span>›</span>';
const coin=symbol=>'<span class="coin" style="--h:'+([...symbol].reduce((a,c)=>a*7+c.codePointAt(0),0)%360)+'">'+esc(symbol.slice(0,2).toUpperCase())+'</span>';
const search=placeholder=>'<input type="search" class="search" aria-label="'+placeholder+'" placeholder="'+placeholder+'">';
const heading=(title,actions="")=>'<div class="heading"><h1>'+esc(title)+'</h1><div class="actions">'+actions+'</div></div>';
const detail=value=>'<div class="detail">'+esc(value)+'</div>';
const details=lines=>(lines||[]).filter(Boolean).map(detail).join("");
const field=(name,label,value="",type="text",required=true)=>'<label>'+esc(label)+'<input autocomplete="off" spellcheck="false" autocapitalize="off" name="'+name+'" type="'+type+'" value="'+esc(value)+'" '+(required?"required":"")+'></label>';
const secret=label=>field("secret",label,"","password");
const select=(name,label,options,index=0)=>'<label>'+esc(label)+'<select name="'+name+'">'+options.map((o,i)=>'<option value="'+i+'" '+(i===index?"selected":"")+'>'+esc(o)+'</option>').join("")+'</select></label>';
const form=(name,fields,label,index=0)=>'<form autocomplete="off" data-submit="'+name+'" data-index="'+index+'">'+fields+'<button class="primary full">'+esc(label)+'</button></form>';
const review=(name,label)=>form(name,'<label class="check"><input type="checkbox" required name="reviewed" value="yes">I have checked the full details above.</label>',label);
const empty=text=>'<div class="empty">'+esc(text)+'</div>';
function quantity(amount) {
  if(amount==null)return "—";
  const [whole,part=""]=amount.split(".");
  const digits=Math.max(6,part.search(/[1-9]/)+4);
  return part.length>digits?"≈ "+whole+"."+part.slice(0,digits):amount;
}
const money=value=>'<span class="end">'+esc(value)+'</span>';
function portfolio(v){
  const actions=["Send","Receive","Swap"].filter(a=>a==="Receive"||!v.watch).map(a=>local(a,icon(a)+a)).join("");
  const rows=v.assets.map((a,i)=>'<div class="asset" data-row>'+
    local("asset",coin(a.symbol)+'<span>'+esc(a.symbol)+'<small>'+esc(a.name)+'</small></span>',i,"left")+
    '<span class="desktop end">'+esc(a.price)+'</span><span class="desktop end" title="'+esc(a.amount)+'">'+esc(quantity(a.amount))+'</span>'+
    '<div class="end"><b>'+esc(a.value)+'</b><small>'+esc(a.holdings.length===1?a.holdings[0].network.split(" (")[0]:a.holdings.length+" accounts")+'</small></div>'+
    btn("pin",a.pinned?"★":"☆",i,"flat")+'</div>').join("");
  return heading("Portfolio",btn("refresh",icon("Refresh")+"Refresh"))+
    '<section class="hero"><svg class="waves" viewBox="0 0 440 410">'+waves+'</svg><div class="inline"><span class="muted">Total balance</span>'+
    btn("visibility",icon("Hide")+'<span class="sr">Toggle balances</span>',0,"flat")+btn("currency",esc(v.currency),0,"flat")+'</div>'+
    '<div class="amount">'+esc(v.total)+'</div><small>24h change &nbsp; '+esc(v.change)+'</small><div class="actions">'+actions+'</div></section>'+
    '<section class="card"><div class="heading"><h2>Assets</h2>'+search("Find an asset")+'</div>'+
    '<div class="columns"><span>Asset</span><span class="desktop end">Price</span><span class="desktop end">Balance</span><span class="end">Value</span></div>'+
    (rows||empty("No assets in this wallet."))+'<div class="actions">'+btn("chains","+ Network",0,"flat")+btn("token","+ Token",0,"flat")+'</div></section>';
}
function dashboard(v){
  if(section==="Portfolio") return portfolio(v);
  if(section==="Wallets") return heading("Wallets",btn("groups","Groups")+btn("addWallet",icon("Add")+"Add wallet",0,"primary"))+
    v.wallets.map((w,i)=>'<section class="card"><div class="heading"><div class="inline">'+coin(w.name)+'<div><h3>'+esc(w.name)+'</h3><small>'+esc(w.kind)+'</small></div></div>'+
      (w.active?'<span class="tag">Active</span>':btn("wallet","Open",i))+'</div><div class="actions">'+btn("rename","Rename",i)+btn("moveWallet","Move",i)+
      (w.kind!=="View"?btn("signText","Sign message",i):"")+btn("verifyText","Verify message",i)+'</div></section>').join("")+
      (v.hasKeys?btn("changePassword","Change wallet password",0,"flat"):"");
  if(section==="Statistics"){
    const assets=v.assets.filter(a=>a.usd>0).sort((a,b)=>b.usd-a.usd);
    const sum=assets.reduce((n,a)=>n+a.usd,0);
    return heading("Statistics")+'<section class="card"><h2>Asset allocation</h2><p>Share of priced assets in this wallet</p>'+
      (assets.map(a=>'<div class="inline">'+coin(a.symbol)+'<b class="grow">'+esc(a.symbol)+'</b>'+money(a.value)+
      '<span class="tag">'+(100*a.usd/sum).toFixed(2)+'%</span></div><div class="bar"><div style="width:'+100*a.usd/sum+'%"></div></div>').join("")||
      empty(v.hidden?"Show balances to see your allocation.":"No priced balances available yet."))+'</section>';
  }
  const contacts=section==="Contacts";
  const rows=contacts?v.contacts.map((c,i)=>'<div class="row" data-row>'+coin(c.name)+'<div class="grow"><b>'+esc(c.name)+'</b><small>'+esc(c.network)+' · '+esc(c.address)+'</small></div>'+
    btn("editContact","Edit",i)+btn("removeContact","Remove",i,"danger flat")+'</div>'):
    v.nodes.map((n,i)=>'<div class="row" data-row>'+coin(n.network)+'<div class="grow"><b>'+esc(n.network)+'</b><small>'+esc(n.explorer)+'</small></div>'+btn("nodes",n.count+" RPCs",i)+'</div>');
  return heading(section,contacts?btn("contact",icon("Add")+"New contact",0,"primary"):"")+
    '<section class="card"><div class="heading">'+search("Search "+section.toLowerCase())+'</div>'+(rows.join("")||empty("Nothing here yet."))+'</section>';
}
function popup(title,body){
  dialog.innerHTML='<div class="heading"><h2 id="dialogTitle">'+esc(title)+'</h2>'+local("close",icon("Close")+'<span class="sr">Close</span>',0,"flat")+'</div>'+body;
  if(!dialog.open)dialog.showModal();
  dialog.scrollTop=0;
}
function choose(intent,index){
  const a=view.assets[index];
  if(!a){
    const options=view.assets.map((asset,i)=>intent==="Swap"&&!asset.holdings.some(h=>h.swap)?"":'<div data-row>'+local(intent,choice(asset.symbol,asset.name),i,"choice")+'</div>').join("");
    return popup(intent,search("Search assets")+(options||empty("No eligible assets in this wallet.")));
  }
  const actions=intent==="asset"?(view.watch?["Receive"]:["Receive","Send","Swap"]):[intent];
  popup(a.name,a.holdings.map(h=>'<div class="detail"><b>'+esc(h.network)+'</b><small>'+esc(h.address)+'</small><div class="actions">'+
    actions.filter(op=>op!=="Swap"||h.swap).map(op=>'<button data-holding="'+op.toLowerCase()+'" data-index="'+index+'" data-address="'+esc(h.address)+'" data-asset="'+esc(h.id)+'">'+icon(op)+op+'</button>').join("")+'</div></div>').join(""));
}

function screen(v){
  const name=()=>field("name","Wallet name",v.name);
  const network=()=>select("index","Network",v.networks,v.index);
  const extra=()=>field("extra","BIP-39 passphrase (optional)","","password",false);
  switch(v.page){
    case "welcome":return ["Add a wallet",'<p>Choose how you want to get started.</p>'+
      [["Create wallet","Generate a new recovery phrase"],["Import recovery phrase","Restore a multichain wallet"],["Import private key","Access a single network"],["Watch an address","View balances without a private key"],...(v.derive?[["Derive wallet",v.derive]]:[])].map(([label,hint],i)=>btn("start",choice(label,hint),i,"choice")).join("")];
    case "create":return ["Create wallet",form("generate",name()+'<label>Recovery phrase length<select name="size">'+v.sizes.map(n=>'<option value="'+n+'">'+n+' words</option>').join("")+'</select></label>',"Generate recovery phrase")];
    case "phrase":return ["Back up your wallet",'<p class="notice">Write down these words in order and store them privately. Anyone with them can access your funds. Do not take screenshots.</p>'+
      '<div class="words">'+v.words.map((word,i)=>'<span><i>'+(i+1)+'</i>'+esc(word)+'</span>').join("")+'</div>'+btn("saved","I wrote them down",0,"primary full")];
    case "backup":return ["Check your backup",form("verify",secret("Word "+v.position),"Verify word")];
    case "extra":return ["BIP-39 passphrase",'<p>This optional passphrase changes your wallet addresses. Back it up separately if you set one.</p>'+form("extra",field("secret","Passphrase (optional)","","password",false),"Continue")];
    case "import":return ["Import recovery phrase",form("import",name()+secret("Recovery phrase")+extra(),"Review addresses")];
    case "preview":return ["Verify your addresses",'<p>Check these against your previous wallet.</p>'+details(v.addresses)+btn("accept","Confirm addresses",0,"primary full")];
    case "key":case "watch":return [v.page==="watch"?"Watch an address":"Import private key",form("key",name()+network()+(v.page==="watch"?field("secret","Public address"):secret("Private key")+field("second","Stake or view key (if needed)","","password",false)+field("height","Monero restore height","","text",false)),"Continue")];
    case "derive":return ["Derive wallet",form("derive",name(),"Derive wallet")];
    case "password":return [v.new?"Protect your wallet":"Verify wallet password",form("password",secret("Wallet password")+(v.new?field("confirm","Repeat password","","password"):""),"Continue")];
    case "unlock":return [v.signing?"Unlock to sign":"Unlock wallet",form("unlock",secret("Wallet password"),v.signing?"Unlock and submit":"Unlock")+btn("back",v.signing?"Cancel":"Browse locked",0,"full")];
    case "scanning":return ["Discovering accounts",'<p>'+esc(v.counts?.[0])+' of '+esc(v.counts?.[1])+' networks checked · '+esc(v.counts?.[2])+' found · '+esc(v.counts?.[3])+' failed</p>'+btn("continue","Open portfolio",0,"primary full")];
    case "receive":return ["Receive "+v.symbol,'<p>Use this address only on '+esc(v.network)+'.</p>'+qr(v.qr)+detail(v.address)+local("copy","Copy address",0,"primary full")];
    case "send":return ["Send "+v.symbol,'<p>'+esc(v.network)+' · '+esc(v.balance)+'</p><small>From</small>'+detail(v.from)+form("prepare",
      (v.recipients.length?'<label>Saved recipients<select id="recipients"><option value="">Enter manually</option>'+v.recipients.map(([n,a],i)=>'<option value="'+i+'">'+esc(n)+" · "+esc(a)+'</option>').join("")+'</select></label>':"")+
      field("recipient","Recipient address",v.recipient)+field("amount","Amount in "+v.symbol,v.amount)+'<label class="check"><input type="checkbox" name="maximum" value="yes">Send maximum available</label>'+field("memo","Memo or tag",v.memo,"text",false)+
      '<label>Network priority<select name="priority"><option value="normal">Normal</option><option value="fast">Fast</option></select></label>',"Review transfer")];
    case "review":return [v.title,details(v.details)+review("sign","Confirm and send")];
    case "result":return [v.title,details(v.details)+btn("back","Done",0,"full primary")];
    case "waiting":return [v.title,"<p>Please wait for the network response.</p>"];
    case "rename":return ["Set name",form("rename",field("name","Name",v.name),"Save")];
    case "changePassword":return ["Change wallet password",form("changePassword",field("current","Current password","","password")+secret("New password")+field("confirm","Confirm new password","","password"),"Change password")];
    case "message":return ["Sign message",details(v.details)+detail(v.hint||"Only sign messages you understand.")+form("message",'<label>Message<textarea name="message" required>'+esc(v.message)+'</textarea></label>',"Review message")];
    case "reviewMessage":return ["Review message",details(v.details)+"<small>Exact message, escaped</small>"+detail('"'+v.message+'"')+(v.pending?"Checking signing permission…":review("signMessage","Sign message"))];
    case "verifyMessage":return ["Verify message",details([v.title,v.format])+form("verifyMessage",field("address","Address",v.address)+'<label>Message<textarea name="message" required>'+esc(v.message)+'</textarea></label>'+field("signature","Signature",v.signature),"Verify")+(v.result?detail(v.result):"")];
    case "pick":return [v.title,(v.groups?btn("newGroup","New group",0,"full"):"")+search("Search options")+v.choices.map((o,i)=>'<div data-row>'+btn("pick",choice(o),i,"choice")+'</div>').join("")];
    case "contact":return ["Contact details",form("save",field("name","Name",v.name)+field("description","Description",v.description,"text",false)+network()+field("address","Address",v.address)+field("memo","Memo or tag",v.memo,"text",false),"Save contact")];
    case "remove":return ["Remove address?",detail(v.name)+btn("remove","Remove address",0,"danger full")];
    case "token":return ["Add token",form("token",network()+field("address","Token address"),"Add token")];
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
function render(previous,submitted){
  const v=view;
  const home=v.page==="home";
  if(home && ["key","password","preview","derive","scanning"].includes(previous?.page))section="Portfolio";
  if(submitted || !home || previous?.assets?.some((a,i)=>a.symbol!==v.assets?.[i]?.symbol)) dialog.close();
  if(!dialog.open)dialog.replaceChildren();
  if(submitted && v.page==="home" && previous?.page==="home" && v.status?.[1])toast(v.status[0]);
  $("#nav").innerHTML=["Portfolio","Wallets","Statistics","Contacts","Networks"].map(name=>'<button data-nav="'+name+'" class="'+(name===section?"selected":"")+'" '+(home?"":"disabled")+'>'+icon(name)+name+'</button>').join("");
  $("#wallet").innerHTML=home?local("wallets",icon("Wallets")+'<span>'+esc(v.wallet||"Wallets")+'</span>⌄'):esc(v.wallet);
  $("#tools").innerHTML=home&&!v.watch?btn(v.locked?"unlock":"lock",icon("Lock")+(v.locked?"Unlock":"Lock"),0,"flat"):"";
  const content=$("#content");
  const query=content.querySelector(".search");
  const focused=query && document.activeElement===query;
  const oldQuery=query?.value;
  if(home){
    content.innerHTML=dashboard(v);
    if(v.status && v.status[0]!==previous?.status?.[0])toast(v.status[0]);
  }else{
    const [title,body]=screen(v);
    const back=!["waiting","scanning","unlock"].includes(v.page)&&(v.page!=="welcome"||v.existing);
    content.innerHTML='<section class="card flow">'+(back?btn("back","← Back",0,"flat"):"")+
      '<h2>'+esc(title)+'</h2>'+(v.error?'<p class="error" role="alert">'+esc(v.error)+'</p>':"")+
      (v.status?.[1]?'<p class="error">'+esc(v.status[0])+'</p>':"")+body+'</section>';
  }
  const next=content.querySelector(".search");
  if(next && previous?.page===v.page && oldQuery){
    next.value=oldQuery;
    filterRows(next);
    if(focused)next.focus();
  }
  if(previous?.page!==v.page) window.scrollTo(0,0);
}
function filterRows(input){
  const query=input.value.trim().toLowerCase();
  for(const row of input.closest("dialog,section").querySelectorAll("[data-row]")){
    row.hidden=!row.textContent.toLowerCase().includes(query);
  }
}
document.addEventListener("input",e=>{if(e.target.matches(".search"))filterRows(e.target)});
document.addEventListener("change",e=>{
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
  const fields=Object.fromEntries(new FormData(f));
  act(f.dataset.submit,Number(fields.index??f.dataset.index),fields);
  for(const input of f.querySelectorAll('input[type="password"]'))input.value="";
});
document.addEventListener("click",async e=>{
  const button=e.target.closest("button");
  if(!button || button.disabled) return;
  const d=button.dataset;
  const index=Number(d.index||0);
  if(d.end!==undefined) return disconnect();
  if(d.nav||d.local==="wallets"){
    section=d.nav||"Wallets";
    render(null,true);
    window.scrollTo(0,0);
  }else if(d.holding){
    act(d.holding,index,{address:d.address,asset:d.asset});
  }else if(d.action){
    if(["wallet","continue","accept","key"].includes(d.action))section="Portfolio";
    act(d.action,index);
  }else if(d.local==="close")dialog.close();
  else if(d.local==="copy"){
    try{await navigator.clipboard.writeText(view.address);toast("Address copied");}
    catch{toast("Select the address and copy it manually.");}
  }else if(d.local) choose(d.local,index<0?undefined:index);
});
