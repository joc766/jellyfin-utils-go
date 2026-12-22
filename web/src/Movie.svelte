<script lang="ts">
  import { Disc3, ArrowLeft, RefreshCw, ChevronDown } from '@lucide/svelte'
  import Activity from './Activity.svelte'
  import Transfer from './Transfer.svelte'
  import TitleArtwork from './TitleArtwork.svelte'
  import { request,overview,bytes,sourceName,type Movie,type Job } from './media'
  import type { Tree } from './title-files'
  let { movie, jobs, online, navigate, reload, initialTree }:{
    movie:Movie; jobs:Job[]; online:boolean; navigate:(page:string,path?:string)=>void; reload:()=>void; initialTree:Tree
  }=$props()
  const summary=$derived(overview(movie,jobs,online))
  const scans=$derived([
    ...(movie.PendingScan ? [['Pending scan '+movie.PendingDisc,movie.PendingScan] as const] : []),
    ...Object.entries(movie.Discs)
  ])
  const folder=$derived(encodeURIComponent(movie.Folder))
  const recent=$derived(summary.related.find(j=>j.Finished)?.ID)
  let history=$state<Job[]>([])
  let error=$state('')
  let busy=$state(false)
  let historyError=$state('')
  $effect(()=>{
    recent
    let stale=false
    historyError=''
    request<Job[]>('/movies/history?folder='+folder)
      .then(data=>{if(!stale)history=data})
      .catch(e=>{if(!stale)historyError=e.message})
    return ()=>{stale=true}
  })
  async function metadata(){
    busy=true
    error=''
    try {
      await request('/movies/metadata','POST',{folder:movie.Folder})
      reload()
    } catch(e){error=(e as Error).message}
    finally {busy=false}
  }
  const visible=(s:string)=>s && s!=='N/A'
</script>

<div class="line">
  <button class="link" onclick={()=>navigate('library')}><ArrowLeft size={16}/>Back to Library</button>
  <button class="icon" aria-label="Recheck files" onclick={reload}><RefreshCw size={17}/></button>
</div>
<TitleArtwork folder={movie.Folder} hasPoster={movie.HasPoster} updated={reload} {jobs}>
    <div class="eyebrow live">{summary.status}</div>
    <h2>{movie.Title}</h2>
    <small>{[movie.Year,movie.Runtime,movie.Genre].filter(visible).join(' · ')}</small>
    {#if visible(movie.Director)}<p>{movie.Director}</p>{/if}
    <small>{movie.IMDb} · {bytes(summary.size)} local</small>
    <button class="link" disabled={busy} onclick={metadata}>{busy?'Fetching…':movie.Metadata?'Refresh OMDb':'Load OMDb details'}</button>
</TitleArtwork>
{#if error}<p class="error" role="alert">{error} Check your OMDb key in Settings.</p>{/if}
{#if !online}
  <p class="offline">Volume offline. File information is from the last successful scan.</p>
{:else}
  <div class="line wrap next">
    {#if summary.status==='Check job'}
      <button class="primary" onclick={()=>navigate('queue')}>View queue</button>
    {/if}
    <button onclick={()=>navigate('disc',movie.Folder)}><Disc3 size={17}/>Scan disc for this movie</button>
  </div>
{/if}
<Transfer folder={movie.Folder} {initialTree} {navigate} {jobs} records={summary.files} onChange={reload}/>
{#each scans as [path,disc]}
  <details class="card">
    <summary class="line"><strong>{path.startsWith('Pending')?path:path.split('/')[3]||'Disc'} · {disc.Label} · {sourceName(disc.Source)}</strong><ChevronDown size={18}/></summary>
    {#each Object.entries(disc.Titles) as [id,title]}
      <p>Title {id} · {title.Duration} · {title.Name} {movie.Discarded[path+'/Title '+id.padStart(2,'0')+'.mkv']?'· Discarded':''}</p>
    {/each}
  </details>
{/each}
<details class="card history">
  <summary class="line"><h2>Movie history <span class="count">{history.length}</span></h2><ChevronDown size={18}/></summary>
  {#if historyError}<p class="error">{historyError}</p>{:else if history.length}<Activity jobs={history}/>{:else}<p>No recorded jobs for this movie yet.</p>{/if}
</details>
