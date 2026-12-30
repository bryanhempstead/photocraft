app.preferences.rulerUnits=Units.PIXELS; app.displayDialogs=DialogModes.NO;
function c(s){return charIDToTypeID(s)} function st(s){return stringIDToTypeID(s)}
function J(v){ if(v===null||v===undefined)return 'null'; if(typeof v=='number')return isFinite(v)?String(v):'null'; if(typeof v=='boolean')return String(v);
 if(typeof v=='string')return '"'+v.replace(/\\/g,'\\\\').replace(/"/g,'\\"').replace(/[\r\n]+/g,' ')+'"';
 if(v instanceof Array){var a=[];for(var i=0;i<v.length;i++)a.push(J(v[i]));return '['+a.join(',')+']'}
 var o=[];for(var k in v)o.push(J(k)+':'+J(v[k]));return '{'+o.join(',')+'}'}
function docGet(k){var r=new ActionReference();r.putProperty(st('property'),st(k));r.putEnumerated(st('document'),st('ordinal'),st('targetEnum'));return executeActionGet(r)}
function info(id){var r=new ActionReference();r.putIdentifier(st('layer'),id);return executeActionGet(r)}
function hasBg(){try{app.activeDocument.backgroundLayer;return true}catch(e){return false}}
function ids(){var n=docGet('numberOfLayers').getInteger(st('numberOfLayers')),o=[];for(var i=hasBg()?0:1;i<=n;i++){var r=new ActionReference();r.putIndex(st('layer'),i);o.push(executeActionGet(r).getInteger(st('layerID')))}return o}
function rectOf(d){return [d.getDouble(st('left')),d.getDouble(st('top')),d.getDouble(st('right')),d.getDouble(st('bottom'))]}
function sel(){var o=[];try{var d=docGet('targetLayersIDs');var l=d.getList(st('targetLayersIDs'));for(var i=0;i<l.count;i++)o.push(l.getReference(i).getIdentifier())}catch(e){}return o}
function tree(){ // bottom-up index; returns rows top-first: name, kind, parent, bounds...
 var a=ids(),rows=[],stack=[],S=sel();
 for(var i=a.length-1;i>=0;i--){var d=info(a[i]);var sec=typeIDToStringID(d.getEnumerationValue(st('layerSection')));
  if(sec=='layerSectionEnd'){stack.pop();continue}
  var n=d.getString(st('name'));var row={n:n,in_:stack.length?stack[stack.length-1]:''};
  var isB=d.hasKey(st('artboardEnabled'))&&d.getBoolean(st('artboardEnabled'));
  row.k=sec=='layerSectionStart'?(isB?'board':'group'):'layer';
  if(isB)row.r=rectOf(d.getObjectValue(st('artboard')).getObjectValue(st('artboardRect')));
  else row.r=rectOf(d.getObjectValue(st('boundsNoEffects')));
  row.vis=d.getBoolean(st('visible'));row.op=Math.round(d.getInteger(st('opacity'))/2.55);row.clip=d.getBoolean(st('group'));
  var s=false;for(var k=0;k<S.length;k++)if(S[k]==a[i])s=true;row.sel=s;
  rows.push(row); if(row.k!='layer')stack.push(n)}
 return rows}
function idOf(n){var a=ids();for(var i=a.length-1;i>=0;i--){var d=info(a[i]);if(d.getString(st('name'))==n)return a[i]}throw 'no layer '+n}
function pick(names){for(var i=0;i<names.length;i++){var r=new ActionReference();r.putIdentifier(st('layer'),idOf(names[i]));var d=new ActionDescriptor();d.putReference(c('null'),r);
  if(i)d.putEnumerated(st('selectionModifier'),st('selectionModifierType'),st('addToSelection'));d.putBoolean(c('MkVs'),false);executeAction(c('slct'),d,DialogModes.NO)}}
function tgt(){var r=new ActionReference();r.putEnumerated(st('layer'),st('ordinal'),st('targetEnum'));return r}
function ev(id,d){return executeAction(st(id),d||undefined,DialogModes.NO)}
function rgb(h){var x=new SolidColor();x.rgb.hexValue=h;return x}
function off(x,y){var o=new ActionDescriptor();o.putUnitDouble(st('horizontal'),st('pixelsUnit'),x);o.putUnitDouble(st('vertical'),st('pixelsUnit'),y);return o}
function rd(r){var o=new ActionDescriptor();o.putDouble(st('top'),r[1]);o.putDouble(st('left'),r[0]);o.putDouble(st('bottom'),r[3]);o.putDouble(st('right'),r[2]);return o}
var D={};
D.doc=function(w,h){first=true;app.documents.add(new UnitValue(w,'px'),new UnitValue(h,'px'),72,'sbs',NewDocumentMode.RGB,DocumentFill.TRANSPARENT)};
var first=false;D.board=function(n,r){var d=new ActionDescriptor(),f=new ActionReference();f.putClass(st('artboardSection'));d.putReference(c('null'),f);d.putObject(st('artboardRect'),st('classFloatRect'),rd(r));ev("make",d);D.rename(n);if(first){first=false;pick(["Layer 1"]);D.del()}pick([n])};
D.rename=function(n){app.activeDocument.activeLayer.name=n};
D.layer=function(n){ev('make',(function(){var d=new ActionDescriptor(),f=new ActionReference();f.putClass(st('layer'));d.putReference(c('null'),f);return d})());D.rename(n)};
D.rect=function(n,r,h){D.layer(n);D.selrect(r,'replace');app.activeDocument.selection.fill(rgb(h));app.activeDocument.selection.deselect()};
D.selrect=function(r,m){app.activeDocument.selection.select([[r[0],r[1]],[r[2],r[1]],[r[2],r[3]],[r[0],r[3]]],{replace:SelectionType.REPLACE,add:SelectionType.EXTEND,subtract:SelectionType.DIMINISH,intersect:SelectionType.INTERSECT}[m||'replace'],0,false)};
D.pick=pick;
D.move=function(x,y){var d=new ActionDescriptor();d.putReference(c('null'),tgt());d.putObject(st('to'),st('offset'),off(x,y));ev('move',d)};
D.setboard=function(r){var d=new ActionDescriptor();d.putReference(c('null'),tgt());var a=new ActionDescriptor();a.putObject(st('artboardRect'),st('classFloatRect'),rd(r));a.putInteger(st('changeSizes'),0);d.putObject(st('artboard'),st('artboard'),a);ev('editArtboardEvent',d)};
D.dup=function(){var d=new ActionDescriptor();d.putReference(c('null'),tgt());d.putInteger(st('version'),5);ev('duplicate',d)};
D.jump=function(){ev('copyToLayer')}; D.cut=function(){executeAction(c('cut '),undefined,DialogModes.NO)}; D.copy=function(){executeAction(c('copy'),undefined,DialogModes.NO)}; D.paste=function(){executeAction(c('past'),undefined,DialogModes.NO)};
D.pasteInPlace=function(){var d=new ActionDescriptor();d.putBoolean(st('inPlace'),true);executeAction(c('past'),d,DialogModes.NO)};
D.group=function(){var d=new ActionDescriptor(),f=new ActionReference();f.putClass(st('layerSection'));d.putReference(c('null'),f);d.putReference(st('from'),tgt());ev('make',d)};
D.ungroup=function(){var d=new ActionDescriptor();d.putReference(c('null'),tgt());ev('ungroupLayersEvent',d)};
D.clip=function(){var d=new ActionDescriptor();d.putReference(c('null'),tgt());ev('groupEvent',d)};
D.unclip=function(){var d=new ActionDescriptor();d.putReference(c('null'),tgt());ev('ungroup',d)};
D.merge=function(){var d=new ActionDescriptor();ev('mergeLayersNew',d)};
D.flatten=function(){app.activeDocument.flatten()}; D.mergeVisible=function(){ev('mergeVisible')};
D.del=function(){var d=new ActionDescriptor();d.putReference(c('null'),tgt());ev('delete',d)};
D.clear=function(){ev('delete')};
D.arr=function(w){var d=new ActionDescriptor(),f=new ActionReference();d.putReference(c('null'),tgt());f.putEnumerated(st('layer'),st('ordinal'),st({forward:'next',backward:'previous',front:'front',back:'back'}[w]));d.putReference(st('to'),f);ev('move',d)};
D.vis=function(b){app.activeDocument.activeLayer.visible=b}; D.op=function(v){app.activeDocument.activeLayer.opacity=v};
D.align=function(w){var d=new ActionDescriptor();d.putReference(c('null'),tgt());d.putEnumerated(st('using'),st('alignDistributeSelector'),st(w));ev('align',d)};
D.dist=function(w){var d=new ActionDescriptor();d.putReference(c('null'),tgt());d.putEnumerated(st('using'),st('alignDistributeSelector'),st(w));ev('distribute',d)};
D.xf=function(o){var d=new ActionDescriptor();d.putReference(c('null'),tgt());d.putEnumerated(st('freeTransformCenterState'),st('quadCenterState'),st(o.at||'QCSAverage'));d.putObject(st('offset'),st('offset'),off(o.dx||0,o.dy||0));
 if(o.w)d.putUnitDouble(st('width'),st('percentUnit'),o.w);if(o.h)d.putUnitDouble(st('height'),st('percentUnit'),o.h);if(o.rot)d.putUnitDouble(st('angle'),st('angleUnit'),o.rot);
 if(o.skew){var s=new ActionDescriptor();s.putUnitDouble(st('horizontal'),st('angleUnit'),o.skew);s.putUnitDouble(st('vertical'),st('angleUnit'),0);d.putObject(st('skew'),st('paint'),s)}
 d.putEnumerated(c('Intr'),c('Intp'),c('Bcbc'));ev('transform',d)};
D.smart=function(){ev('newPlacedLayer')};
D.all=function(){app.activeDocument.selection.selectAll()}; D.none=function(){app.activeDocument.selection.deselect()}; D.inverse=function(){app.activeDocument.selection.invert()};
D.expand=function(n){app.activeDocument.selection.expand(new UnitValue(n,'px'))}; D.contract=function(n){app.activeDocument.selection.contract(new UnitValue(n,'px'))};
D.smooth=function(n){app.activeDocument.selection.smooth(new UnitValue(n,'px'))}; D.border=function(n){app.activeDocument.selection.selectBorder(new UnitValue(n,'px'))};
D.feather=function(n){app.activeDocument.selection.feather(new UnitValue(n,'px'))};
D.lock=function(w){var d=new ActionDescriptor();d.putReference(c('null'),tgt());var l=new ActionDescriptor(),k=new ActionDescriptor();k.putBoolean(st(w),true);l.putObject(st('layerLocking'),st('layerLocking'),k);d.putObject(st('to'),st('layer'),l);ev('set',d)};
D.selAllLayers=function(){var d=new ActionDescriptor();d.putReference(c('null'),tgt());ev('selectAllLayers',d)};
D.crop=function(r){app.activeDocument.crop([r[0],r[1],r[2],r[3]])};
D.rotCanvas=function(a){app.activeDocument.rotateCanvas(a)};
D.canvas=function(w,h,a){app.activeDocument.resizeCanvas(new UnitValue(w,'px'),new UnitValue(h,'px'),AnchorPosition[a])};
D.imgsize=function(w,h){app.activeDocument.resizeImage(new UnitValue(w,'px'),new UnitValue(h,'px'),72,ResampleMethod.NEARESTNEIGHBOR)};
D.trim=function(){app.activeDocument.trim(TrimType.TRANSPARENT)}; D.reveal=function(){app.activeDocument.revealAll()};
function state(){var d=app.activeDocument,o={size:[d.width.as('px'),d.height.as('px')],rows:tree(),selb:null};
 try{var b=d.selection.bounds;o.selb=[b[0].as('px'),b[1].as('px'),b[2].as('px'),b[3].as('px')]}catch(e){}return o}
var _s,_o,_e;
function go1(){for(var i=1;i<_s.length;i++){try{D[_s[i][0]].apply(null,_s[i].slice(1))}catch(e){_o.err.push(_s[i][0]+': '+e)}} try{_o.state=state()}catch(e){_o.err.push('state: '+e+' '+e.line)}}
function run(name,steps){_o={name:name,err:[]};_s=steps;try{D[steps[0][0]].apply(null,steps[0].slice(1));app.activeDocument.suspendHistory('sbs','go1()')}catch(e){_o.err.push('run: '+e)}
 while(app.documents.length&&app.activeDocument.name.indexOf('sbs')==0)app.activeDocument.close(SaveOptions.DONOTSAVECHANGES);return _o}
D.menu=function(k){app.runMenuItem(k.length==4?c(k):st(k))};
D.boardFrom=function(n){var d=new ActionDescriptor(),f=new ActionReference();f.putClass(st('artboardSection'));d.putReference(c('null'),f);d.putReference(st('from'),tgt());ev('make',d);D.rename(n)};
D.moveTo=function(names,idx){pick(names);var d=new ActionDescriptor();d.putReference(c('null'),tgt());var f=new ActionReference();f.putIndex(st('layer'),idx);d.putReference(st('to'),f);d.putBoolean(st('adjustment'),false);d.putInteger(st('version'),5);ev('move',d)};
D.savepng=function(f){var o=new ExportOptionsSaveForWeb();o.format=SaveDocumentType.PNG;o.PNG8=false;o.transparency=true;o.quality=100;app.activeDocument.exportDocument(new File(f),ExportType.SAVEFORWEB,o)};D.savepsd=function(f){var o=new PhotoshopSaveOptions();o.layers=true;o.embedColorProfile=true;app.activeDocument.saveAs(new File(f),o,true)};
D.fillAll=function(h){app.activeDocument.selection.selectAll();app.activeDocument.selection.fill(rgb(h));app.activeDocument.selection.deselect()};
