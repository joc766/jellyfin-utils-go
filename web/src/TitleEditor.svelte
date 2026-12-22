<script lang="ts">
  import { untrack } from 'svelte'
  import { request, clockTime, type RawTitle } from './media'
  import { basename } from './title-files'

  let {item,advance,busy=$bindable(),copies,copyError}:{
    item:RawTitle;advance:(item:RawTitle,output?:string)=>void;busy:boolean;copies?:string[];copyError:boolean
  }=$props()
  const original=untrack(()=>item)
  const input=original.Path
  const root=input.split('/').slice(0,3).join('/')
  const file=basename(input)
  const folder=basename(root)
  const tv=root.startsWith('raw/tv/')
  const title=folder.replace(/ \([^()]*\) \[imdbid-tt\d+\]$/, '')
  const old=input.slice(root.length+1)
  const extra=old.startsWith('extras/')
  const code=!extra && tv && file.match(/S(\d+)E(\d+)/i)
  let role=$state(extra?'extra':code?'episode':!tv && file==='trailer.mkv'?'trailer':file===folder+'.mkv'?'feature':'')
  let season=$state<number | undefined>(code?+code[1]:undefined)
  let episode=$state<number | undefined>(code?+code[2]:undefined)
  let name=$state(extra?file.slice(0,-4):'')
  let error=$state('')
  let duration=$state(original.Duration)
  let mode=$state('')
  let percent=$state(10)
  let previewStatus=$state('')
  let playID=$state(0)
  function stream(video:HTMLVideoElement) {
    video.play().catch(err=>{if(err.name==='NotAllowedError') previewStatus='Press play to start.'})
    return () => {
      video.pause()
      video.removeAttribute('src')
      video.load()
    }
  }
  const pad=(n:number)=>String(n).padStart(2,'0')
  const target=$derived(role==='feature'?folder+'.mkv':role==='trailer'?'trailer.mkv':
    role==='extra'?`extras/${name.trim() || file.slice(0,-4)}.mkv`:
    role==='episode' && season!=null && episode!=null?`Season ${pad(season)}/${title} S${pad(season)}E${pad(episode)}.mkv`:'')
  const playback=$derived((mode==='frame'?'/frame?':'/play?')+new URLSearchParams({input,mode,percent:String(percent)}))
  function preview(next:string) {
    previewStatus=next==='clip'?'Preparing 12-second preview…':next?'Loading preview…':''
    playID++
    mode=next
  }
  $effect(()=>{
    if(original.Duration) return
    const controller=new AbortController()
    request<{Duration:number}>('/probe?input='+encodeURIComponent(input),'GET',undefined,controller.signal)
      .then(data=>{if(data.Duration>0) duration=clockTime(data.Duration)}).catch(()=>{})
    return ()=>controller.abort()
  })
  async function save(remove=false) {
    if(busy || (!remove && (!target || target===old))) return
    if(remove && !confirm(`Permanently delete this local raw file?\n\n${input}\n\nThis cannot be undone.`)) return
    busy=true
    error=''
    preview('')
    try {
      const revision=original.Revision
      if(remove) {
        await request('/title','DELETE',{input,revision})
        advance(item,'')
      } else {
        const result=await request<{output:string}>('/organize','POST',{input,revision,role,name,season,episode})
        advance(item,result.output)
      }
    } catch(e) {error=(e as Error).message}
    finally {busy=false}
  }
</script>

<article>
  <strong>{old}</strong>
  {#if duration}<small>{duration}</small>{/if}
  <div class="row previewActions">
    <select aria-label="Clip or frame position" bind:value={percent} onchange={()=>{if(mode==='full') preview('clip')}}>
      <option value={0}>Start</option>
      {#each [10,25,50,75,90] as n}<option value={n}>{n}%</option>{/each}
    </select>
    <button onclick={()=>preview('clip')}>Play 12s</button>
    <button onclick={()=>preview('frame')}>Show frame</button>
    <button class="link" onclick={()=>preview('full')}>Play full title</button>
  </div>
  {#if mode}
    {#key `${playID}:${playback}`}
      {#if mode==='frame'}
        <img src={playback} alt={'Preview of '+file} onload={()=>previewStatus=''} onerror={()=>previewStatus='Frame unavailable. Try another position.'}/>
      {:else}
        <!-- svelte-ignore a11y_media_has_caption (The local FFmpeg preview has no subtitle track.) -->
        <video {@attach stream} src={playback} controls playsinline onloadeddata={()=>previewStatus=''} onerror={()=>previewStatus='Video unavailable. Try a frame.'}></video>
      {/if}
    {/key}
    <p role="status">{previewStatus}</p>
    <button class="link" onclick={()=>preview('')}>Close preview</button>
  {/if}
  <form onsubmit={event=>{event.preventDefault();save()}}>
    <fieldset disabled={busy}>
      <label>Save as
        <select aria-label={'Role for '+file} bind:value={role} required>
          <option value="">Choose a role…</option>
          {#if tv}
            <option value="episode">Episode</option>
          {:else}
            <option value="feature">Main feature</option>
            <option value="trailer">Trailer</option>
          {/if}
          <option value="extra">Special feature</option>
        </select>
      </label>
      {#if role==='episode'}
        <div class="numbers">
          <label>Season<input type="number" required min="0" max="999" bind:value={season}/></label>
          <label>Episode<input type="number" required min="1" max="9999" bind:value={episode}/></label>
        </div>
      {:else if role==='extra'}
        <label>Extra name<input placeholder={file.slice(0,-4)} bind:value={name}/></label>
      {/if}
      {#if target}<p class="target">Local raw → {target}</p>{/if}
      <small>Only the local raw file changes. Compressed and Jellyfin copies keep their filenames.</small>
      {#each copies ?? [] as copy}<small class="retained">{copy}</small>{/each}
      {#if original.Output && !copies?.some(copy=>copy.startsWith('Compressed ·'))}<small class="retained">Recorded output · {original.Output}</small>{/if}
      {#if copyError}<small class="retained">Couldn’t check all copies.</small>
      {:else if !copies}<small>Checking copies…</small>{/if}
      {#if error}<p role="alert" class="error">{error}</p>{/if}
      <div class="row wrap">
        <button class="primary" disabled={!target || target===old}>{item.Pending?'Save & next':'Save correction'}</button>
        {#if item.Pending}<button type="button" onclick={()=>advance(item)}>Skip for now</button>{/if}
      </div>
      {#if item.Pending}<button type="button" class="link danger" onclick={()=>save(true)}>Delete title</button>{/if}
    </fieldset>
  </form>
</article>

<style>
  article {min-width:0}
  img,video {display:block;width:100%;max-height:50vh;background:#10191e;border-radius:8px;margin:10px 0}
  .previewActions select {width:80px;margin:0}
  .row {margin:14px 0}
  .numbers {display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:12px}
  .target {color:var(--mint);background:var(--bg);padding:10px;border-radius:8px}
  .retained {color:#ffcf90;margin-top:5px}
</style>
