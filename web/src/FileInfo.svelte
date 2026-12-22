<script lang="ts">
  import { ChevronDown, HardDrive, Server, X } from '@lucide/svelte'
  import { onMount, type Snippet } from 'svelte'
  import { bytes, clockTime, encodingLabel, request, sourceName, type EncodeOptions } from './media'
  import { basename, video, type FileEntry } from './title-files'
  import CompressedPreview from './CompressedPreview.svelte'

  type Stream = {
    index: number; codec_type: string; codec_name?: string; width?: number; height?: number
    channels?: number; channel_layout?: string; bit_rate?: string; sample_rate?: string
    tags?: {language?:string;title?:string}
  }
  type Details = {
    Name: string; Bytes: number; Modified: number; Revision?:string; Encoding?: EncodeOptions; ProbeError?:string
    Probe?: {format?: {duration?:string;bit_rate?:string;format_name?:string}; streams?: Stream[]}
  }
  let {path,side='local',title,file,close,children,lastEncode}:{
    path:string;side?:'local'|'remote';title:string;file?:FileEntry;close:()=>void;children?:Snippet;lastEncode?:EncodeOptions
  }=$props()
  let dialog: HTMLDialogElement
  let info=$state.raw<Details>()
  let busy=$state(false)
  let error=$state('')
  let refresh=$state(0)
  let lastRefresh=0
  const format=$derived(info?.Probe?.format)
  const location=$derived(side==='remote'?'Jellyfin':'Local drive')
  const streams=$derived(info?.Probe?.streams ?? [])
  const picture=$derived(streams.find(s=>s.codec_type==='video'))
  const audio=$derived(streams.filter(s=>s.codec_type==='audio'))
  const modified=$derived(info?.Modified ?? file?.Modified)
  const settings=$derived(info?.Encoding ?? lastEncode)
  const codecNames:Record<string,string>={h264:'H.264',hevc:'H.265',ac3:'AC-3',eac3:'E-AC-3',truehd:'TrueHD'}
  function codec(stream:Stream) {
    const name=stream.codec_name
    return name?codecNames[name] ?? name.toUpperCase():'Unknown'
  }
  function audioLabel(stream:Stream) {
    const channels=stream.channel_layout?.split('(')[0] || (stream.channels?`${stream.channels} ch`:'')
    const lang=stream.tags?.language
    return [codec(stream),channels,lang && lang!=='und'?lang.toUpperCase():''].filter(Boolean).join(' · ')
  }
  function audioSettings(options:EncodeOptions) {
    if(options.Audio==='none') return 'No audio'
    if(options.Tracks?.length) return `AAC · Tracks ${options.Tracks.map(i=>i+1).join(', ')}`
    const mode=options.Audio==='copy'?'Stereo AAC + original':options.Audio==='surround'?'Stereo AAC + 5.1 AAC':options.Audio==='stereo'?'Stereo AAC':'Auto'
    return `${mode} · Track ${options.Track+1}`
  }
  onMount(()=>{
    const element=dialog
    element.showModal()
    return ()=>element.close()
  })
  function bitrate(value?:string) {
    const bitsPerSecond=Number(value)
    if (!Number.isFinite(bitsPerSecond) || bitsPerSecond<=0) return 'Unknown'
    if (bitsPerSecond>=1000000) {
      return `${(bitsPerSecond/1000000).toLocaleString(undefined,{maximumFractionDigits:2})} Mb/s`
    }
    return `${(bitsPerSecond/1000).toLocaleString(undefined,{maximumFractionDigits:1})} kb/s`
  }
  $effect(()=>{
    const revision=file?.Revision
    const query=new URLSearchParams({path,side})
    const probe=refresh!==lastRefresh
    lastRefresh=refresh
    const remote=side==='remote'
    error=''
    info=undefined
    busy=video(path)
    if(!video(path)) return
    const controller=new AbortController()
    async function load(run:boolean) {
      const signal=AbortSignal.any([controller.signal,AbortSignal.timeout(22000)])
      const result=await request<Details>('/media/info?'+query,run?'POST':'GET',undefined,signal)
      if(controller.signal.aborted) return
      if(revision && result.Revision && revision!==result.Revision) throw Error('File changed. Refresh the file comparison.')
      info=result
      if(remote && !run && !result.Probe && !result.ProbeError) await load(true)
    }
    load(probe).catch(e=>{if(!controller.signal.aborted) error=e.message})
      .finally(()=>{if(!controller.signal.aborted) busy=false})
    return ()=>controller.abort()
  })
</script>

<dialog class="file-info" bind:this={dialog} aria-label={`${location} · ${title}`} onclose={close}>
  <div class="heading">
    <div class="line">
      <div>
        <small>{#if side==='local'}<HardDrive size={15}/>{:else}<Server size={15}/>{/if}{location}
          · {path.startsWith('raw/')?'Raw':'Compressed'}
        </small>
        <h2>{title}</h2>
      </div>
      <button class="icon" aria-label="Close file information" onclick={()=>dialog.close()}><X size={20}/></button>
    </div>
  </div>
  {#key `${side}:${path}`}
    <div class="body">
      <p class="filename">{basename(path)}</p>
      <dl>
        {#if file || info}<dt>Size</dt><dd>{bytes(info?.Bytes ?? file!.Bytes)}</dd>{/if}
        {#if modified}<dt>Modified</dt><dd>{new Date(modified).toLocaleString()}</dd>{/if}
        {#if picture?.width && picture.height}
          <dt>Resolution</dt><dd>{picture.width} × {picture.height}</dd>
        {:else if file?.Tag?.Height}<dt>Resolution</dt><dd>{file.Tag.Height}p</dd>{/if}
        {#if Number(format?.duration)>0}<dt>Duration</dt><dd>{clockTime(Number(format?.duration))}</dd>{/if}
        {#if format?.bit_rate}<dt>Overall bitrate</dt><dd>{bitrate(format.bit_rate)}</dd>{/if}
        {#if picture}<dt>Video</dt><dd>{codec(picture)}</dd>{/if}
        {#each audio.slice(0,2) as track,i}
          <dt>Audio {i+1}</dt><dd>{audioLabel(track)}</dd>
        {/each}
      </dl>
      {#if busy}<p role="status">Reading {side==='remote'?'Jellyfin':'local'} file information…</p>{/if}
      {#if error || info?.ProbeError}<p class="error" role="alert">{error || info?.ProbeError}</p>{/if}
      {#if video(path)}
        {#if path.startsWith('compressed/')}
          <CompressedPreview {path} {side} revision={file?.Revision ?? info?.Revision}/>
        {/if}
        <details>
          <summary>Stream details{audio.length>2?` · ${audio.length} audio tracks`:''}<ChevronDown size={16}/></summary>
          {#each streams as stream (stream.index)}
            <p><strong>#{stream.index} · {stream.codec_type} · {stream.codec_name || 'Unknown codec'}</strong><br/>
              {[
                stream.width && stream.height ? `${stream.width} × ${stream.height}` : '',
                stream.channels ? `${stream.channels} channels${stream.channel_layout?' · '+stream.channel_layout:''}`:'',
                stream.sample_rate ? `${Number(stream.sample_rate)/1000} kHz` : '',
                Number(stream.bit_rate)>0 ? bitrate(stream.bit_rate) : '',
                stream.tags?.language,stream.tags?.title
              ].filter(Boolean).join(' · ')}
            </p>
          {/each}
          <button disabled={busy} onclick={()=>refresh++}>Run ffprobe{side==='remote'?' on server':''}</button>
        </details>
      {/if}
      {#if settings}
        <details>
          <summary>{info?.Encoding?'Compression settings':'Last encode settings'}<ChevronDown size={16}/></summary>
          <dl>
            <dt>Source</dt><dd>{sourceName(settings.Source)}</dd>
            <dt>Video</dt><dd>{encodingLabel(settings)} · {settings.Preset || 'slow'}{settings.Tune?` · ${settings.Tune}`:''}</dd>
            <dt>Height</dt><dd>{settings.Height?`${settings.Height}p`:'Source height'}</dd>
            <dt>Auto crop</dt><dd>{settings.DetectCrop?'On':'Off'}</dd>
            <dt>Deinterlace</dt><dd>{settings.Deinterlace || 'auto'} · {settings.Parity || 'auto'} field order</dd>
            <dt>Level 4.1</dt><dd>{settings.Level41?'On':'Off'}</dd>
            <dt>Audio</dt><dd>{audioSettings(settings)}</dd>
          </dl>
        </details>
      {/if}
      {@render children?.()}
    </div>
  {/key}
</dialog>

<style>
  :global(html:has(dialog.file-info[open])) {overflow:hidden}
  dialog {width:480px;max-width:94vw;max-height:min(90dvh,820px);padding:0;overflow:hidden}
  dialog[open] {display:flex;flex-direction:column}
  .heading {padding:16px var(--inset);border-bottom:1px solid var(--border)}
  .heading .line {margin:0}
  .heading small {display:flex;align-items:center;gap:6px;color:var(--mint)}
  .heading button {margin-right:-8px}
  .body {padding:0 var(--inset) var(--inset);overflow:auto;overscroll-behavior:contain}
  .filename {font-size:13px;user-select:text}
  dl {margin:0 0 6px;grid-template-columns:auto minmax(0,1fr)}
  dt,dd {padding:7px 0;font-size:13px}
  dd {padding-left:10px}
  summary {display:flex;align-items:center;justify-content:space-between;min-height:44px;font-size:14px}
  @media(max-width:720px) {
    dialog {inset:auto 0 0;width:100%;max-width:none;max-height:92dvh;margin:0;border-radius:20px 20px 0 0;border-bottom:0}
    .body {padding-bottom:calc(var(--inset) + env(safe-area-inset-bottom))}
  }
  @media(max-width:720px) and (prefers-reduced-motion:no-preference) {
    dialog[open] {animation:slide .18s ease-out}
    @keyframes slide {from {transform:translateY(100%)}}
  }
</style>
