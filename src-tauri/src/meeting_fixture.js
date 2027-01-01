// 作り物の会議データ
(() => {
  const T=[['日程',[['撮影日',[['3月12日(木)に決定',0],['集合は朝9時',1]]],['納品日',[['4月5日納品、10日公開',2]]]]],
  ['予算',[['撮影費',[['48万円(税別)',3]]],['編集費',[['ショート5本で4万円',4],['修正は2回まで込み',5]]]]],
  ['準備',[['場所',[['ひばり台スタジオを仮押さえ',6]]],['機材',[]],['衣装',[]]]],
  ['宿題',[['こちら',[['台本の初稿を火曜まで',7]]],['先方',[['見積書の確認を金曜まで',8]]]]]];
  const U=[[42,'高橋さん','撮影日は三月十二日の木曜でお願いします。'],[65,'自分','では集合は朝九時にしましょう。'],[130,'自分','納品は四月五日、公開は四月十日で進めます。'],[271,'高橋さん','撮影費は税別四十八万円で大丈夫です。'],[362,'自分','編集費はショート五本で四万円です。'],[400,'自分','修正は二回まで含みます。'],[558,'高橋さん','場所は前回と同じひばり台スタジオを仮で押さえました。'],[725,'自分','台本の初稿は、来週の火曜までに送ります。'],[750,'高橋さん','見積書は金曜までに確認しておきます。']];
  window.__fixture = (talk, mode='meeting') => {
    const app=window.__scriptMapApp; const st=app.getState();
    const n=(id,parentId,label,x={})=>({id,parentId,isFloating:false,label,rawQuote:null,isRawBlock:false,status:'todo',x:0,y:0,scriptBlockId:null,linkGroupId:null,linkColor:null,collapsed:false,revision:1,...x});
    const nodes=[n('r',null,'春の撮影の打ち合わせ')], links=[], blocks=[];
    T.forEach((t,i)=>{nodes.push(n('t'+i,'r',t[0])); t[1].forEach((m,j)=>{const id=`m${i}_${j}`; const sb=mode==='shoot'?'sb'+id:null; if(sb) blocks.push({id:sb,order:blocks.length,heading:m[0],content:m[0],status:talk&&m[1].length?'spoken':'todo',linkGroupId:null,linkColor:null}); nodes.push(n(id,'t'+i,m[0],{scriptBlockId:sb,status:talk&&m[1].length?'spoken':'todo'})); if(talk) m[1].forEach((c,k)=>{const cid=`c${i}_${j}_${k}`; nodes.push(n(cid,id,c[0],{summaryEngine:'ai-auto-structure',aiLabel:c[0],status:'spoken',linkGroupId:'g'+cid,linkColor:'blue'})); links.push({id:'l'+cid,linkGroupId:'g'+cid,linkColor:'blue',scriptBlockId:null,transcriptSegmentId:'s'+c[1],mindNodeId:cid,quoteText:U[c[1]][2],startOffset:0,endOffset:U[c[1]][2].length});});});});
    const segs=talk?U.map((u,i)=>({id:'s'+i,order:i,t:u[0],timestampLabel:`${String(Math.floor(u[0]/60)).padStart(2,'0')}:${String(u[0]%60).padStart(2,'0')}`,speaker:u[1],speakerId:null,channel:null,text:u[2],rawText:u[2]})):[];
    return {id:'fx-'+(talk?'t':'b')+mode,title:'春の撮影の打ち合わせ',scriptText:'',scriptBlocks:blocks,transcriptSegments:segs,mindNodes:nodes,highlightLinks:links,boundaries:[],summaries:[],cues:[],markers:[],inboxItems:talk?[{id:'i1',text:'駐車場は当日の朝に確認',segmentId:null,speaker:'',timestampLabel:'',createdAtMs:1}]:[],editHistory:[],aiMessages:[],session:{startedAtMs:null,accumulatedSec:768},workMode:mode,talkMarks:1,
      meetingContext:{client:'株式会社サンプル',selfMembers:'山田',otherMembers:'高橋さん',topic:'春の撮影の日程、予算、準備するもの',terms:'',memo:''},mapPlan:{mode:'frame',instruction:''}};
  };
  window.__min=()=>({builtAtMs:1,sourceKey:'9:'+U.reduce((a,u)=>a+u[2].length,0),engineLabel:'Claude',items:[['decision','撮影は3月12日(木)、集合は朝9時',0],['decision','納品は4月5日、公開は4月10日',2],['decision','撮影費は48万円(税別)',3],['decision','編集費はショート5本で4万円、修正は2回まで込み',4],['todo','台本の初稿を送る',7,'自分','来週火曜まで'],['todo','見積書を確認する',8,'高橋さん','金曜まで'],['open','ひばり台スタジオを本予約にするか',6]].map((x,i)=>({id:'mi'+i,kind:x[0],text:x[1],segId:'s'+x[2],owner:x[3]||'',due:x[4]||''})),removed:[]});
})();
