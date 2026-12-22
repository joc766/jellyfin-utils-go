<script lang="ts">
  import { RefreshCw, Check, Disc3 } from '@lucide/svelte'
  import { untrack } from 'svelte'
  import { request, titleJobs, bytes, type LatestDisc, type Job, type RawTitle } from './media'
  import { basename, dirname, descriptors, findTitle, filenameOrder, titleFiles, type Entry, type Preview } from './title-files'
  import TitleEditor from './TitleEditor.svelte'

  let {root,disc,jobs,navigate,reload}:{
    root:string; disc?:LatestDisc; jobs:Job[]; navigate:(page:string,path?:string)=>void; reload:()=>void
  }=$props()
  const folder=$derived(basename(root))
  const kind=$derived(root.split('/')[1])
  const related=$derived(titleJobs(jobs,kind,folder))
  const completed=$derived(related.filter(j=>j.Finished).map(j=>j.ID).join())
  const rips=$derived((disc?.Jobs ?? []).map(saved=>jobs.find(j=>j.ID===saved.ID) ?? saved).sort((a,b)=>a.ID-b.ID))
  const remaining=$derived(rips.filter(j=>!j.Finished))
  const failed=$derived(rips.filter(j=>j.Finished && j.Status!=='completed'))
  const active=$derived(remaining.find(j=>j.Status==='running'))
  const origins=$derived(new Set(disc?.Jobs.map(job=>job.Media?.Output)))
  const locked=$derived(new Set(related.filter(j=>!j.Finished && !j.Media?.Input).map(j=>j.Media?.Output)))
  let files=$state.raw<RawTitle[]>([])
  let savedView=$state(false)
  let chosen=$state('')
  let skipped=$state<string[]>([])
  let notice=$state('')
  let problem=$state('')
  let loading=$state(true)
  let busy=$state(false)
  let revision=$state(0)
  let copies=$state.raw<Map<string,string[]>>()
  let copyError=$state(false)
  const available=$derived(files.filter(f=>!locked.has(f.Path) && (!disc ||
    f.ScanID===disc.ScanID && origins.has(f.Origin))))
  const pending=$derived(available.filter(f=>f.Pending))
  const showOrganizer=$derived(!disc || !!(remaining.length || failed.length || pending.length || problem))
  const hasFiles=$derived(available.length>0)
  const saved=$derived(available.filter(f=>!f.Pending))
  const visible=$derived(savedView?saved:pending)
  const relative=(path:string)=>path.slice(root.length+1)
  const group=(f:RawTitle)=>dirname(relative(f.Pending?f.Path:f.Origin || f.Path))
  const groups=$derived([...new Set(visible.map(group))].sort(filenameOrder.compare))
  const current=$derived(visible.find(f=>f.Path===chosen) ?? visible.find(f=>!skipped.includes(f.Path)))

  // Only publication and explicit refresh change the editor's inventory.
  // Percent updates never remount a preview or replace a draft.
  $effect(()=>{
    completed
    revision
    let stale=false
    const path=root
    const initial=untrack(()=>loading)
    request<RawTitle[]>('/organize?root='+encodeURIComponent(path)).then(data=>{
      if(stale) return
      files=data.sort((a,b)=>filenameOrder.compare(a.Path,b.Path))
      if(initial && !disc && !pending.length && saved.length) savedView=true
      if(current) chosen=current.Path
      loading=false
      problem=''
    }).catch(err=>{if(!stale){problem=err.message; loading=false}})
    return ()=>{stale=true}
  })

  // Let local review start even when the Jellyfin server is unreachable.
  $effect(()=>{
    completed
    revision
    if(!showOrganizer || !hasFiles) return
    const name=folder, library=kind
    const snapshot=untrack(()=>related)
    const controller=new AbortController()
    const signal=controller.signal
    copies=undefined
    copyError=false
    const lookup=async (side:string)=>findTitle(await request<Entry[]>(`/library/titles?side=${side}&kind=${library}`,'GET',undefined,signal),name)
    Promise.all([lookup('local'),lookup('remote').catch(()=>undefined)]).then(async ([local,remote])=>{
      const inventories=await Promise.all(descriptors(library,name,local,remote).map(async i=>({
        ...i,plan:await request<Preview>('/movies/transfer/preview','POST',{
          folder:i.localFolder,remoteFolder:i.remoteFolder,library,tree:i.tree
        },signal)
      })))
      if(signal.aborted) return
      const found=new Map<string,string[]>()
      for(const row of titleFiles(inventories,[],snapshot)) {
        if(!row.raw?.local) continue
        const names=[]
        if(row.compressed?.local) names.push(`Compressed · ${row.compressed.name}`)
        if(row.raw.remote) names.push(`Jellyfin raw · ${row.raw.remote.Name}`)
        if(row.compressed?.remote) names.push(`Jellyfin compressed · ${row.compressed.remote.Name}`)
        found.set(row.raw.inventory.localRoot+'/'+row.raw.name,names)
      }
      copies=found
      copyError=inventories.some(i=>i.plan.RemoteError || i.plan.LocalError)
    }).catch(()=>{if(!signal.aborted) copyError=true})
    return ()=>controller.abort()
  })

  function select(path:string) {
    chosen=path
    skipped=skipped.filter(p=>p!==path)
    notice=''
  }
  function view(organized:boolean) {
    savedView=organized
    skipped=[]
    select(visible[0]?.Path ?? '')
  }
  function advance(item:RawTitle,output?:string) {
    const index=visible.indexOf(item)
    const next=[...visible.slice(index+1),...visible.slice(0,index)].find(f=>!skipped.includes(f.Path))
    if(output===undefined) {
      skipped=[...skipped,item.Path]
      notice=`Skipped ${basename(item.Path)}. It stays in Needs attention.`
    } else {
      notice=output?`Saved: ${relative(output)}`:`Deleted ${basename(item.Path)}`
      files=files.filter(f=>f.Path!==item.Path)
      revision++
      reload()
    }
    chosen=savedView && output?output:next?.Path ?? ''
  }
</script>

{#if showOrganizer}
<section class="card workflow organizer" id="reviewFiles">
  {#if disc}<div class="eyebrow live"><Disc3 size={16}/>Organize this disc</div>{/if}
  <div class="line">
    <h2>{folder.split(' [imdbid-')[0]}</h2>
    <button class="icon" disabled={busy} aria-label="Refresh titles" onclick={()=>revision++}><RefreshCw size={17}/></button>
  </div>
  {#if disc}
    <small>{[disc.Dir.split('/')[3],disc.Label].filter(Boolean).join(' · ')}</small>
    <div class="line wrap">
      <strong>{rips.length-remaining.length-failed.length} of {rips.length} ripped</strong>
      <button class="link" onclick={()=>navigate('queue')}>View queue</button>
    </div>
    {#if active}
      <small>Ripping {basename(active.Media!.Output)} · {Math.floor(active.Percent)}%</small>
      <progress aria-label="Title rip progress" max="100" value={active.Percent}></progress>
    {/if}
    {#if remaining.length}
      <details>
        <summary>{remaining.length} unfinished {remaining.length===1?'rip':'rips'}</summary>
        {#each remaining as job}<small>{basename(job.Media!.Output)} · {job.Media?.RipDuration} · {job.Status}</small>{/each}
      </details>
    {/if}
    {#each failed as job}<p class="error">{basename(job.Media!.Output)} · {job.Status}. {job.ErrMsg}</p>{/each}
  {/if}
  <div class="segments">
    <button disabled={busy} aria-pressed={!savedView} onclick={()=>view(false)}>To review ({pending.length})</button>
    <button disabled={busy} aria-pressed={savedView} onclick={()=>view(true)}>Already organized ({saved.length})</button>
  </div>
  {#if notice}<p class="live" role="status">{notice}</p>{/if}
  {#if problem}<p class="error" role="alert">{problem}</p>
  {:else if loading}<p>Loading local titles…</p>
  {:else if !visible.length}
    <p>{savedView?'No saved titles here yet.':remaining.length?'Finished titles will appear here as they’re ready.':
      saved.length?'All available titles are organized.':'No numbered titles to review.'}</p>
  {:else}
    <div class="layout">
      <div class="list">
        {#each groups as dir}
          {#if !disc && (dir || groups.length>1)}<h3>{dir || 'Title folder'}</h3>{/if}
          {#each visible.filter(f=>group(f)===dir) as file (file.Path)}
            <button class="file" disabled={busy} aria-pressed={current===file} onclick={()=>select(file.Path)}>
              <span class="grow">{file.Pending?basename(file.Path):relative(file.Path)}
                <small>{file.Duration || bytes(file.Bytes)} · {skipped.includes(file.Path)?'Skipped':file.Pending?'Needs review':'Organized'}</small>
              </span>
              {#if current===file}<Check size={16}/>{/if}
            </button>
          {/each}
        {/each}
      </div>
      {#if current}
        {#key current.Path+':'+current.Revision}
          <TitleEditor item={current} {advance} bind:busy copies={copies && (copies.get(current.Path) ?? [])} {copyError}/>
        {/key}
      {:else}
        <button onclick={()=>view(false)}>Review skipped titles</button>
      {/if}
    </div>
  {/if}
  {#if disc}
    <button class="link" onclick={()=>navigate('review',root)}>Organize all titles for this {kind==='tv'?'show':'movie'}</button>
  {/if}
</section>
{/if}

<style>
  .organizer {margin-top:18px}
  .segments {margin-block:16px}
  .segments button {flex:1;padding-inline:4px}
  .layout {display:grid;grid-template-columns:minmax(155px,1fr) minmax(0,2fr);align-items:start;gap:18px}
  .list {max-height:52vh;overflow:auto;border:1px solid var(--border);border-radius:12px}
  .file {padding:11px}
  .file[aria-pressed=true] {background:var(--deep);color:var(--mint)}
  h3 {padding:9px 11px;background:var(--bg);font-size:13px}
  @media(max-width:700px) {
    .layout {grid-template-columns:minmax(0,1fr);gap:14px}
    .list {max-height:180px}
    .segments button {font-size:12px}
  }
</style>
