<script lang="ts">
  import { Film, HardDrive, Info, MoreVertical, RefreshCw, Search, Server, Trash2, Tv } from '@lucide/svelte'
  import { untrack } from 'svelte'
  import { bytes, overview, request, titleJobs, titleJobStatus, type Job, type LibraryData, type Movie } from './media'
  import FileInfo from './FileInfo.svelte'
  import BackupBadge from './BackupBadge.svelte'
  import {findTitle,scoreLabel,trees,versionName,type Tree,type QualityScore} from './title-files'

  type Entry = {Folder:string; Raw:boolean; Compressed:boolean; Artwork?:string; ArtworkOnly?:boolean; Empty?:boolean; HasPoster?:boolean; PosterPath?:string; SelectedPoster?:boolean; RawFolder?:string; CompressedFolder?:string; VMAF?:QualityScore[]}
  type Collection = {titles:Entry[]; loading:boolean; error:string}
  type Missing = Record<string,{Raw:number;Compressed:number}>
  let { library,jobs,navigate,reload,kind=$bindable('movie'),tree=$bindable<Tree>('compressed'),query=$bindable(''),localOnly=$bindable(false) }:{
    library?:LibraryData; jobs:Job[]; navigate:(page:string,path?:string)=>void
    reload:()=>void; kind?:string; tree?:Tree; query?:string; localOnly?:boolean
  }=$props()
  const sides = [{id:'local',title:'Local',icon:HardDrive},{id:'remote',title:'Remote',icon:Server}]
  const collections = $state<Record<string,Collection>>({})
  let version=$state(0)
  let missing=$state.raw<Missing>()
  let missingError=$state('')
  let broken=$state<Record<string,boolean>>({})
  let inspecting=$state('')
  let menu=$state('')
  let confirmDelete=$state('')
  let deleteBusy=$state(false)
  let deleteError=$state('')
  let menuDialog=$state<HTMLDialogElement>()
  let deleteDialog=$state<HTMLDialogElement>()

  async function load(side:string,type:string,signal:AbortSignal) {
    const key=`${side}/${type}`
    collections[key]={titles:collections[key]?.titles ?? [],loading:true,error:''}
    try {
      const titles=await request<Entry[]>(`/library/titles?side=${side}&kind=${type}`,'GET',undefined,AbortSignal.any([signal,AbortSignal.timeout(20000)]))
      if (!signal.aborted) collections[key]={titles,loading:false,error:''}
    } catch(e) {
      if (!signal.aborted) collections[key]={...collections[key],loading:false,error:(e as Error).message}
    }
  }
  const completedTransfers=$derived(jobs.filter(job=>job.Finished && (job.Media?.Kind==='transfer' || job.Media?.Kind==='download')).map(job=>job.ID).join(','))
  const completedLocal=$derived(jobs.filter(job=>job.Finished && job.Media?.Output &&
    (job.Media.Output.startsWith('raw/') || job.Media.Options || job.Media.Kind==='vmaf')).map(job=>job.ID).join(','))
  $effect(()=>{
    const type=kind
    version
    completedTransfers
    completedLocal
    const controller=new AbortController()
    untrack(()=>void load('local',type,controller.signal))
    return ()=>controller.abort()
  })
  $effect(()=>{
    if (!localOnly) return
    const type=kind
    version
    completedTransfers
    completedLocal
    const controller=new AbortController()
    const signal=AbortSignal.any([controller.signal,AbortSignal.timeout(20000)])
    missing=undefined
    missingError=''
    request<Missing>(`/library/local-only?kind=${type}`,'GET',undefined,signal)
      .then(result=>{if(!controller.signal.aborted) missing=result})
      .catch((e:Error)=>{if(!controller.signal.aborted) missingError=e.message})
    return ()=>controller.abort()
  })
  $effect(()=>{
    const type=kind
    version
    completedTransfers
    const controller=new AbortController()
    untrack(()=>void load('remote',type,controller.signal))
    return ()=>controller.abort()
  })

  const imdb = (name:string)=>name.match(/\[(?:imdbid-)?(tt\d+)\]$/i)?.[1].toLowerCase()
  const cleanName = (name:string)=>name.replace(/\s+\[(?:imdbid-)?tt\d+\]$/i,'')
  let byFolder=$derived(new Map(library?.Movies.map(movie=>[movie.Folder,movie])))
  let byID=$derived(new Map(library?.Movies.map(movie=>[movie.IMDb,movie])))

  function localEntries(items:Entry[]) {
    const visible=new Map(items.filter(item=>!item.ArtworkOnly).map(item=>[item.Folder,item]))
    if (kind==='movie') {
      for (const movie of library?.Movies ?? []) {
        if (!items.some(item=>[item.Folder,item.RawFolder,item.CompressedFolder].includes(movie.Folder))) {
          visible.set(movie.Folder,{Folder:movie.Folder,Raw:false,Compressed:false})
        }
      }
    }
    return [...visible.values()].sort((a,b)=>a.Folder.localeCompare(b.Folder))
  }
  function card(entry:Entry,side:string) {
    const id=imdb(entry.Folder)
    const movie = kind==='movie' ? byFolder.get(entry.Folder) || byFolder.get(entry.RawFolder ?? '') || byID.get(id ?? '') : undefined
    const artwork=entry.Artwork ? '/library/artwork?side='+side+'&path='+encodeURIComponent(entry.Artwork) : ''
    const cached=id && (entry.HasPoster || byID.get(id)?.HasPoster)
      ? '/library/poster?imdb='+encodeURIComponent(id) : ''
    const chosen=id && entry.PosterPath
      ? '/tmdb/artwork?'+new URLSearchParams({imdb:id,art:'poster',path:entry.PosterPath}) : ''
    const status = movie && side==='local' ? overview(movie,jobs,library?.Online ?? false) : undefined
    const files=status?.files.filter(f=>tree==='raw'?f.RawRevision:f.OutputRevision) ?? []
    const file=files.find(f=>f.Role==='Main feature') ?? files[0]
    const scores=tree==='compressed'?entry.VMAF ?? []:[]
    const feature=scores.find(test=>test.Output===file?.Output && file?.Role==='Main feature')
    const score=feature ?? (scores.length===1?scores[0]:undefined)
    const label=score && !feature ? files.find(f=>f.Output===score.Output)?.Role ||
      score.Output.match(/S\d+E\d+/i)?.[0] : ''
    const remoteCollection=collections[`remote/${kind}`]
    const remoteTitles=side==='local' && !remoteCollection?.loading && !remoteCollection?.error ? remoteCollection?.titles ?? [] : []
    const remote=findTitle(remoteTitles,entry.Folder)
    const related=titleJobs(jobs,kind,entry.Folder,entry.RawFolder,entry.CompressedFolder,movie?.Folder)
    const active=related.find(job=>!job.Finished && job.Status!=='queued') ?? related.find(job=>!job.Finished)
    const last=related.find(job=>job.Finished)
    const review=tree==='raw' && side==='local' && library?.Online ? kind==='tv'?library.TVReview?.[entry.RawFolder || entry.Folder]:status?.review : 0
    const deletable=side==='local' && ((!entry.Raw && !entry.Compressed) || !!entry.Empty)
    const options=side==='local' && (deletable || (!!file && !!library?.Online))
    return {entry,movie,status,review,file,remote,active,deletable,options,key:`${side}/${kind}/${tree}/${entry.Folder}`,
      size:files.reduce((sum,file)=>sum+(tree==='raw'?file.RawBytes:file.OutputBytes),0),
      quality:score?[label,scoreLabel(score)].filter(Boolean).join(' · '):scores.length?`VMAF · ${scores.length} files`:'',
      backupBusy:related.some(job=>!job.Finished),
      backupRevision:last?`${last.ID}:${last.Status}`:'',
      title:movie?.Title || cleanName(entry.Folder),
      poster:[chosen,entry.SelectedPoster?cached:'',artwork,cached].find(src=>src && !broken[src]),
      version:entry.Raw || entry.Compressed?versionName[tree]:''
    }
  }
  function open(entry:Entry,side:string,movie?:Movie) {
    if (movie) navigate('movie',movie.Folder)
    else navigate('files',`${side}/${tree}/${kind}/${entry.Folder}`)
  }
  function missingLabel(counts:Missing[string]) {
    return `${counts[tree==='raw'?'Raw':'Compressed']} ${versionName[tree]}`
  }
  async function removeEmpty() {
    const row=deleteRow
    if(!row || deleteBusy) return
    deleteBusy=true
    deleteError=''
    try {
      await request('/library/remove-empty','POST',{kind,folder:row.entry.Folder})
      deleteDialog?.close()
      version++
      reload()
    } catch(e) {deleteError=(e as Error).message}
    finally {deleteBusy=false}
  }
  const shelves=$derived(sides.map(side=>{
    const collection=collections[`${side.id}/${kind}`]
    const items=side.id==='local'?localEntries(collection?.titles ?? []):collection?.titles ?? []
    const key=tree==='raw'?'Raw':'Compressed'
    const entries=items.filter(entry=>entry[key] || (tree==='raw' && side.id==='local' && !entry.Raw && !entry.Compressed))
    const rows=entries.filter(e=>[e.Folder,e.RawFolder,e.CompressedFolder,byFolder.get(e.Folder)?.Title].filter(Boolean).join(' ').toLowerCase().includes(query.trim().toLowerCase()))
      .map(entry=>card(entry,side.id))
    return {side,collection,entries,rows:localOnly && side.id==='local'?rows.filter(row=>missing?.[row.entry.Folder]?.[key]):rows}
  }))
  const allRows=$derived(shelves.flatMap(shelf=>shelf.rows))
  const menuRow=$derived(allRows.find(row=>row.key===menu))
  const deleteRow=$derived(allRows.find(row=>row.key===confirmDelete))
  const inspectRow=$derived(allRows.find(row=>row.key===inspecting))
  $effect(()=>{
    const element=menuDialog
    if(!element) return
    element.showModal()
    return ()=>element.close()
  })
  $effect(()=>{
    const element=deleteDialog
    if(!element) return
    element.showModal()
    return ()=>element.close()
  })
</script>

<div class="line wrap library-controls">
  <div class="segments" aria-label="Library type">
    <button aria-pressed={kind==='movie'} onclick={()=>kind='movie'}><Film size={16}/>Movies</button>
    <button aria-pressed={kind==='tv'} onclick={()=>kind='tv'}><Tv size={16}/>TV shows</button>
  </div>
  <div class="segments" role="group" aria-label="Library version">
    {#each trees as version (version)}
      <button aria-pressed={tree===version} onclick={()=>tree=version}>{versionName[version]}</button>
    {/each}
  </div>
  <label class="search"><Search size={17}/><input type="search" placeholder="Search local and remote titles" aria-label="Search library" bind:value={query}/></label>
  <button aria-pressed={localOnly} onclick={()=>localOnly=!localOnly}><HardDrive size={16}/>Local only</button>
  <button class="icon" aria-label="Refresh library" onclick={()=>{version++;reload()}}><RefreshCw size={18}/></button>
</div>

{#if localOnly && missingError}
  <p class="error" role="alert">Could not compare local and Jellyfin videos: {missingError}</p>
{:else if localOnly && !missing}
  <p role="status">Checking which local Raw and Compressed videos are missing from Jellyfin…</p>
{:else}
{#each shelves.filter(shelf=>!localOnly || shelf.side.id==='local') as {side,collection,entries,rows} (side.id)}
  <section class="library-shelf" aria-label={`${side.title} titles`}>
    <div class="line shelf-heading">
      <h2><side.icon size={19}/>{side.title}<span class="count">{localOnly?rows.length:entries.length}</span></h2>
      <small>{side.id==='local'?'On this Mac':'On the Jellyfin server'}</small>
    </div>
    {#if collection?.error}<p class="error" role="alert">{collection.error}</p>{/if}
    {#if collection?.loading && !entries.length}
      <p role="status">Loading {side.title.toLowerCase()} titles…</p>
    {:else if collection && !collection.error && !entries.length}
      <p>No {tree} titles in this collection.</p>
    {/if}
    {#if entries.length}
      <div class="movieList">
        {#each rows as row (row.key)}
          <div class={['title-entry',{'has-menu':row.options}]}>
            <button class="card movieCard" onclick={()=>open(row.entry,side.id,row.movie)}>
              {#if row.poster}
                <img class="poster" src={row.poster} loading="lazy" alt="" onerror={event=>broken[event.currentTarget.getAttribute('src') ?? '']=true}/>
              {:else}
                <span class="poster">{#if kind==='movie'}<Film size={24}/>{:else}<Tv size={24}/>{/if}</span>
              {/if}
              <span class="grow">
                <strong>{row.title}</strong>
                 {#if row.movie?.Year}<small>{row.movie.Year}{row.version?' · '+row.version:''}</small>{:else if row.version}<small>{row.version}</small>{/if}
                {#if localOnly && missing?.[row.entry.Folder]}
                  <span class="stage attention">{missingLabel(missing[row.entry.Folder])} local only</span>
                {/if}
                {#if row.review}<span class="stage attention">{row.review} to review</span>
                {:else if row.active}<span class="stage">{titleJobStatus(row.active)}</span>
                 {:else if row.status && !row.version}<span class={['stage',{attention:row.status.attention}]}>{row.status.status}</span>{/if}
                 {#if row.size}<small>{bytes(row.size)} local</small>{/if}
                {#if row.quality}<small class="quality">{row.quality}</small>{/if}
                {#if !localOnly && row.remote && !collection?.loading && !collection?.error && (row.entry.Raw || row.entry.Compressed)}
                  <BackupBadge {kind} folder={row.entry.Folder}
                    remoteRaw={row.remote.RawFolder} remoteCompressed={row.remote.CompressedFolder} busy={row.backupBusy} jobRevision={row.backupRevision}/>
                {/if}
              </span>
            </button>
            {#if row.options}
              <button class="icon card-menu" aria-label={`Options for ${row.title}`} aria-haspopup="dialog" onclick={()=>menu=row.key}><MoreVertical size={17}/></button>
            {/if}
          </div>
        {:else}
          <p>{localOnly?'No titles with local videos missing from Jellyfin match this view.':'No titles match your search.'}</p>
        {/each}
      </div>
    {/if}
  </section>
{/each}
{/if}

{#if menuRow}
  <dialog bind:this={menuDialog} class="options" aria-label={`Options for ${menuRow.title}`}
    onclose={()=>menu=''} onclick={event=>{if(event.target===menuDialog)menuDialog?.close()}}>
    <h2>{menuRow.title}</h2>
    <div class="menu-actions">
      {#if menuRow.file && library?.Online}
        <button onclick={()=>{inspecting=menuRow.key;menu=''}}><Info size={16}/>File information</button>
      {/if}
      {#if menuRow.deletable}
        <button class="danger" onclick={()=>{confirmDelete=menuRow.key;menu=''}}><Trash2 size={16}/>Delete title…</button>
      {/if}
      <button onclick={()=>menu=''}>Close</button>
    </div>
  </dialog>
{/if}

{#if deleteRow}
  <dialog bind:this={deleteDialog} aria-label="Delete empty title"
    oncancel={event=>{if(deleteBusy)event.preventDefault()}} onclose={()=>{confirmDelete='';deleteError=''}}>
    <h2>Delete {deleteRow.title}?</h2>
    <p>This title has no local media files. Deleting permanently removes any leftover empty folders and its library record. Ignored files such as .DS_Store are discarded.</p>
    {#if deleteError}<p class="error" role="alert">{deleteError}</p>{/if}
    <div class="line wrap">
      <button disabled={deleteBusy} onclick={()=>deleteDialog?.close()}>Keep title</button>
      <button class="danger" disabled={deleteBusy} onclick={removeEmpty}>{deleteBusy?'Deleting…':'Delete permanently'}</button>
    </div>
  </dialog>
{/if}

{#if inspectRow?.file && library?.Online}
  <FileInfo path={tree==='raw'?inspectRow.file.Raw:inspectRow.file.Output} title={inspectRow.title} close={()=>inspecting=''}/>
{/if}

<style>
  .library-controls {margin-bottom:20px}
  .quality {color:var(--mint);font-variant-numeric:tabular-nums}
  .library-controls > [aria-pressed=true] {border-color:var(--mint);color:var(--mint)}
  .library-controls .search {flex:1 1 200px;margin:0}
  .library-shelf {margin-bottom:26px}
  .shelf-heading {margin-bottom:12px;flex-wrap:wrap}
  h2 {display:flex;align-items:center;gap:8px}
  .title-entry {position:relative;display:flex;align-items:center;gap:4px;min-width:0}
  .title-entry > .movieCard {flex:1;min-width:0;height:100%}
  .title-entry.has-menu > .movieCard {padding-right:48px}
  .card-menu {position:absolute;right:8px;top:50%;transform:translateY(-50%)}
  .options h2 {margin-bottom:12px}
  .menu-actions {display:flex;flex-direction:column;gap:8px}
  .menu-actions button {display:flex;align-items:center;gap:8px;justify-content:flex-start;width:100%}
</style>
