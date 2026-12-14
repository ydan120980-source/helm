'use strict';
// Electron preload supplies the reduced snapshot. HTTP review server replaces this file.
if(window.usageTransport){
  const transport=window.usageTransport;
  let previous=null,revision=null,fullRequest=null;
  const fullSnapshot=()=>{
    if(!fullRequest)fullRequest=transport.get(null).then(unpack).finally(()=>{fullRequest=null;});
    return fullRequest;
  };
  const unpack=async value=>{
    if(!value||typeof value!=='object')return value;
    const hasPacked=Object.hasOwn(value,'snapshotPacked');
    if(!Object.hasOwn(value,'snapshotBytes')&&!hasPacked)return value;
    const {snapshotBytes,snapshotPacked,...state}=value,raw=hasPacked?snapshotPacked:snapshotBytes,start=performance.now();let snapshot=null;
    if(raw!=null){
      if(state.snapshotRevision===revision)snapshot=previous;
      else if(revision===null||state.snapshotRevision>revision){
        const encoded=hasPacked?raw:JSON.parse(new TextDecoder().decode(raw));
        if(encoded.codec==='LocalUsageDeltaV1'&&encoded.baseRevision!==revision)return fullSnapshot();
        snapshot=window.snapshotCodec.unpack(encoded,{consume:true,previous,revision});
        previous=snapshot;revision=state.snapshotRevision;
      }
    }
    performance.clearMeasures('usage:decode');performance.measure('usage:decode',{start,end:performance.now()});return {...state,snapshot};
  };
  const unpackNested=async value=>value&&typeof value==='object'&&value.state?{...value,state:await unpack(value.state)}:value;
  const wrap=(fn,decoder)=>typeof fn==='function'?(...args)=>fn(...args).then(decoder):fn;
  // Parsing in the page avoids freezing/copying tens of thousands of row objects
  // through contextBridge. Consumers still receive the same reduced state shape.
  Object.defineProperty(window,'usageBridge',{enumerable:true,value:Object.freeze({
    ...transport,
    sessions:selection=>transport.sessions(selection).then(value=>value?.schemaVersion==='SessionListV1'?value:window.sessionListCodec.unpackAsync(value)),
    get:revision=>transport.get(revision).then(unpack),
    refresh:revision=>transport.refresh(revision).then(unpack),
    setEnabled:wrap(transport.setEnabled,unpack),
    setRefreshInterval:wrap(transport.setRefreshInterval,unpack),
    setSubscription:wrap(transport.setSubscription,unpack),
    chooseSource:wrap(transport.chooseSource,unpack),
    changeSource:wrap(transport.changeSource,unpackNested),
    customApply:wrap(transport.customApply,unpackNested),
    customChange:wrap(transport.customChange,unpackNested),
  })});
}
