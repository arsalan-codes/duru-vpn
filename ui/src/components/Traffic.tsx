import { useEffect, useRef, useState } from "react";
import type { Busy, ExitCheck, UiState } from "../types";
import { Icon } from "../icons";

type Sample = { at: number; down: number; up: number; packets: number };
type Counter = NonNullable<UiState["network"]> & {at:number};

function size(value:number) {
  const scale = Math.min(3, Math.floor(Math.log(Math.max(1,value))/Math.log(1024)));
  return (value/1024**scale).toFixed(scale ? 1 : 0)+" "+["B","KB","MB","GB"][scale];
}

export function Traffic({data,connected,exit,busy,onTest,route}:{
  data: UiState; connected:boolean; exit:ExitCheck|null; busy:Busy; onTest:()=>void; route:string;
}) {
  const [tab,setTab] = useState("Usage");
  const [range,setRange] = useState("Session");
  const [expanded,setExpanded] = useState(false);
  const [points,setPoints] = useState<Sample[]>([]);
  const [latency,setLatency] = useState<number[]>([]);
  const [total,setTotal] = useState(0);
  const previous = useRef<Counter|null>(null);
  const session = connected ? data.snapshot?.started_at : null;
  useEffect(()=>{
    previous.current=null;
    setPoints([]);
    setTotal(0);
    setLatency([]);
  },[session]);
  useEffect(()=>{
    if (connected && exit) setLatency(list=>[...list.slice(-39),exit.latency_ms]);
  },[exit,connected]);
  useEffect(()=>{
    const next = data.network;
    const prev = previous.current;
    const at = Date.now();
    previous.current = next && connected ? {...next,at} : null;
    if (!connected || !next || !prev || next.name !== prev.name || next.rx < prev.rx ||
        next.tx < prev.tx || next.packets < prev.packets || at <= prev.at) return;
    const sample = { at,down:next.rx-prev.rx,up:next.tx-prev.tx,packets:next.packets-prev.packets };
    setPoints(list=>[...list.filter(p=>p.at>at-300000),sample]);
    setTotal(value=>value+sample.down+sample.up);
  },[data,connected]);
  const current = points.at(-1);
  const values = tab==="Latency" ? latency : points.slice(-48).map(p=>tab==="Packets" ? p.packets : p.down+p.up);
  const max = Math.max(1,...values);
  const recent = points.filter(p=>Date.now()-p.at<300000).reduce((sum,p)=>sum+p.down+p.up,0);
  const measured = !!data.network && connected && !!current;
  return <>
    <div className="tabs">{["Usage","Latency","Packets","Route"].map(name=>
      <button key={name} aria-pressed={tab===name} onClick={()=>setTab(name)}>{name}</button>)}</div>
    <div className="graph">
      {tab==="Route" ? <strong>{route}</strong> : tab==="Latency" && !latency.length ? "Run an exit check to measure latency" :
        !values.length || (tab!=="Latency" && !measured) ? (connected ? "Waiting for interface counters" : "Connect to see live statistics") :
        <>{values.map((v,i)=><b key={i} style={{height:Math.max(1,80*v/max)+"%"}}/>)}
          <small>{tab==="Usage" ? size(values.at(-1)!) : values.at(-1)+(tab==="Latency" ? " ms" : " packets")}</small></>}
    </div>
    <button className="line" onClick={()=>setExpanded(!expanded)} aria-expanded={expanded}>
      <i className="round"><Icon name="activity" size={22}/></i>
      <div><strong>Interface traffic</strong><small>{data.network?.name ?? "Counters unavailable"}</small></div>
      <span>{measured ? "↓ "+size(current.down)+"  ↑ "+size(current.up) : "—"}</span>
    </button>
    {expanded && <p className="hint">Bytes and packets per update include all traffic on the displayed interface. Statistics start when Torbor observes a connected session.</p>}
    <button className="line" onClick={onTest} disabled={!connected || busy!==null}>
      <i className="round"><Icon name="globe" size={21}/></i>
      <div><strong>Check exit latency</strong><small>{connected && exit ? exit.ip : "IP address and response time"}</small></div>
      <span>{busy==="test" ? "Testing…" : connected && exit ? exit.latency_ms+" ms" : "—"}</span>
    </button>
    <h2>Statistics</h2>
    <div className="tabs">{["5 min","Session"].map(r=><button key={r} aria-pressed={r===range} onClick={()=>setRange(r)}>{r}</button>)}</div>
    <div className="line"><i><Icon name="activity" size={19}/></i>Data transferred<span>{measured ? size(range==="Session" ? total : recent) : "—"}</span></div>
  </>;
}
