<script lang="ts">
  import { Image, Upload, X } from '@lucide/svelte'
  import { untrack, type Snippet } from 'svelte'
  import { request, titleJobs, titleJobStatus, type Job } from './media'
  import TMDbGallery from './TMDbGallery.svelte'

  type Slot = 'poster'|'thumb'
  type Entry = {Folder:string; RawFolder?:string; CompressedFolder?:string; Artwork?:string; Thumb?:string; HasPoster?:boolean}
  type Status = {Uploaded?:boolean; Destination?:string; Fingerprint?:string; Replace?:boolean}
  type Selection = {Poster:string; Thumb:string; HasPoster:boolean; HasThumb:boolean}
  const slots=['poster','thumb'] as const
  const label={poster:'Poster',thumb:'Thumb'}
  let { folder, side='local', kind='movie', hasPoster=false, updated, jobs, children }:{
    folder:string; side?:string; kind?:string; hasPoster?:boolean; updated?:()=>void
    children:Snippet; jobs:Job[]
  }=$props()
  let entries=$state.raw<{side:string;entry:Entry}[]>([])
  let selection=$state<Selection>({Poster:'',Thumb:'',HasPoster:false,HasThumb:false})
  let statuses=$state<Partial<Record<Slot, Status>>>({})
  let statusErrors=$state<Partial<Record<Slot, string>>>({})
  let version=$state(0)
  let broken=$state<Record<string,boolean>>({})
  let dimensions=$state<Record<string,string>>({})
  let dialog:HTMLDialogElement
  let editing=$state<Slot>()
  let choosingOMDb=$state(false)
  let choosingTMDb=$state('')
  const choosing=$derived(choosingOMDb || !!choosingTMDb)
  let uploading=$state<Slot>()
  let chooserError=$state('')
  let uploadError=$state('')
  let queued=$state<Partial<Record<Slot, number>>>({})
  const related=$derived(titleJobs(jobs,kind,folder).filter(job=>job.Media?.Kind==='transfer' || job.Media?.Kind==='download'))
  const completion=$derived(related.filter(job=>job.Finished).map(job=>job.ID).join(','))
  function artworkJob(art:Slot) {
    return related.find(job=>{
      const filename=(job.Media?.Output?.split('/').at(-1) ?? '').toLowerCase()
      const pattern=art==='poster'?/(?:^(?:poster|cover|folder)|-poster)\.(?:jpe?g|png|webp)$/:/(?:^(?:thumb|thumbnail|landscape)|-thumb)\.(?:jpe?g|png|webp)$/
      return job.ID===queued[art] || pattern.test(filename)
    })
  }
  const imdb=$derived(folder.match(/\[(?:imdbid-)?(tt[0-9]{5,12})\]$/i)?.[1].toLowerCase())
  const cached=$derived({
    poster:!!imdb && (selection.HasPoster || hasPoster || entries.some(({entry})=>entry.HasPoster)),
    thumb:!!imdb && selection.HasThumb
  })

  function findEntry(list:Entry[], name:string, id?:string) {
    const exact=list.find(entry=>[entry.Folder,entry.RawFolder,entry.CompressedFolder].includes(name))
    if(exact || !id) return exact
    const matches=list.filter(entry=>entry.Folder.match(/\[(?:imdbid-)?(tt[0-9]{5,12})\]$/i)?.[1].toLowerCase()===id)
    return matches.length===1 ? matches[0] : undefined
  }

  function artworkURL(art:Slot) {
    const fileKey=art==='poster'?'Artwork':'Thumb'
    const files=entries.map(({side,entry})=>entry[fileKey]
      ? '/library/artwork?'+new URLSearchParams({side,path:entry[fileKey]!}) : '')
    const saved=cached[art] && imdb ? '/library/poster?'+new URLSearchParams({imdb,art,v:String(version)}) : ''
    return [saved,...files].find(src=>src && !broken[src])
  }
  const poster=$derived(artworkURL('poster'))
  const thumb=$derived(artworkURL('thumb'))
  const previews=$derived(slots.map(art=>({art,preview:art==='poster'?poster:thumb})))

  $effect(()=>{
    const name=folder
    completion
    const id=imdb
    const type=kind
    const sides=[side,side==='local'?'remote':'local']
    const controller=new AbortController()
    Promise.all(sides.map(async side=>{
      try {
        const list=await request<Entry[]>(`/library/titles?side=${side}&kind=${type}`,'GET',undefined,controller.signal)
        const entry=findEntry(list,name,id)
        return entry ? [{side,entry}] : []
      } catch { return [] }
    })).then(results=>{if(!controller.signal.aborted) entries=results.flat()})
    if(id) {
      const initialVersion=untrack(()=>version)
      request<Selection>('/tmdb/selection?imdb='+encodeURIComponent(id),'GET',undefined,controller.signal)
        .then(result=>{if(!controller.signal.aborted && version===initialVersion) selection=result})
        .catch(()=>{})
    }
    return ()=>controller.abort()
  })

  $effect(()=>{
    version
    completion
    const name=folder
    const type=kind
    const enabled=slots.filter(art=>cached[art])
    if(!enabled.length || uploading) return
    const controller=new AbortController()
    let timer:number
    async function check() {
      await Promise.all(enabled.map(async art=>{
        try {
          const signal=AbortSignal.any([controller.signal,AbortSignal.timeout(12000)])
          const result=await request<Status>('/library/poster-status?'+new URLSearchParams({folder:name,kind:type,art}),'GET',undefined,signal)
          if(!controller.signal.aborted) {
            statuses[art]=result
            delete statusErrors[art]
          }
        } catch(e) {
          if(!controller.signal.aborted) {
            delete statuses[art]
            statusErrors[art]=(e as Error).message
          }
        }
      }))
      if(!controller.signal.aborted) timer=window.setTimeout(check,20000)
    }
    void check()
    return ()=>{controller.abort();clearTimeout(timer)}
  })

  function edit(art:Slot) {
    editing=art
    chooserError=''
    dialog.showModal()
  }

  function committed(art:Slot, path='') {
    if(art==='poster') {
      selection.Poster=path
      selection.HasPoster=true
    } else {
      selection.Thumb=path
      selection.HasThumb=true
    }
    delete statuses[art]
    delete queued[art]
    delete statusErrors[art]
    uploadError=''
    version++
    dialog.close()
    updated?.()
  }

  async function useOMDb(art:Slot) {
    if(!imdb || choosing) return
    choosingOMDb=true
    chooserError=''
    try {
      await request('/library/poster','POST',{imdb,kind:kind==='tv'?'series':'movie',art})
      committed(art)
    } catch(e) {
      chooserError=(e as Error).message
    } finally { choosingOMDb=false }
  }

  async function upload(art:Slot) {
    const plan=statuses[art]
    if(uploading || !plan?.Fingerprint) return
    if(plan.Replace && !confirm(`Replace the Jellyfin ${art} at ${plan.Destination}?`)) return
    uploading=art
    uploadError=''
    try {
      const result=await request<{taskID:number}>('/library/poster-upload','POST',{folder,kind,art,fingerprint:plan.Fingerprint,replace:!!plan.Replace})
      queued[art]=result.taskID
    } catch(e) {
      uploadError=(e as Error).message
      delete statuses[art]
      version++
    } finally { uploading=undefined }
  }
</script>

<section class="card movieHero">
  <div class="grow">{@render children()}</div>
</section>

{#if imdb || poster || thumb}
  <section class="card" aria-label="Artwork">
    <h2>Artwork</h2>
    {#each previews as {art,preview} (art)}
      {const job=$derived(artworkJob(art))}
      <div class="line artwork-row">
        {#if preview}
          <img class={art==='poster'?'artwork-poster':'thumb'} src={preview} alt={art==='poster'?'Portrait poster':'Wide thumb'}
            onload={({currentTarget:image})=>{
              if(image instanceof HTMLImageElement) dimensions[preview]=`${image.naturalWidth} × ${image.naturalHeight} px`
            }}
            onerror={()=>broken[preview]=true}/>
        {/if}
        <div class="grow">
          <strong>{label[art]}</strong>
          {#if preview && dimensions[preview]}<small>{dimensions[preview]}</small>{/if}
          {#if imdb}
            <div class="line wrap">
              <button class="link" onclick={()=>edit(art)}><Image size={16}/>Choose {art}</button>
              {#if statuses[art]?.Fingerprint}
                <button class="link" disabled={!!uploading || (!!job && !job.Finished)} onclick={()=>upload(art)}><Upload size={16}/>{uploading===art?'Queueing…':`Upload ${art} to Jellyfin`}</button>
              {/if}
            </div>
          {/if}
          {#if job && !job.Finished}
            <small role="status">{label[art]} · {titleJobStatus(job)}</small>
          {:else if statuses[art]?.Uploaded}
            <small role="status">{label[art]} already on Jellyfin.</small>
          {:else if job?.Status==='failed' && job.ID===queued[art]}
            <small role="status">{label[art]} upload failed. {job.ErrMsg}</small>
          {:else if queued[art] && !job}
            <small role="status">{label[art]} upload queued.</small>
          {:else if cached[art]}
            <small>{statusErrors[art] ?? (statuses[art]?'Saved in Media Manager.':'Checking Jellyfin…')}</small>
          {:else if art==='thumb' && !thumb}
            <small>Wide artwork for browsing tiles.</small>
          {/if}
        </div>
      </div>
    {/each}
    {#if uploadError}<p class="error" role="alert">{uploadError}</p>{/if}
  </section>
{/if}

<dialog bind:this={dialog} aria-label="Choose artwork" onclose={()=>editing=undefined} oncancel={event=>{if(choosing) event.preventDefault()}}>
  {#if editing && imdb}
    <div class="line">
      <h2 class="grow">Choose {editing}</h2>
      <button class="icon" aria-label="Close artwork chooser" disabled={choosing} onclick={()=>dialog.close()}><X size={18}/></button>
    </div>
    <button class="link" disabled={choosing} onclick={()=>{if(editing) void useOMDb(editing)}}>
      {choosingOMDb?'Loading OMDb image…':'Use OMDb image'}
    </button>
    {#if editing==='thumb'}<small>OMDb’s image is cropped to fit a wide tile. TMDb offers native wide images.</small>{/if}
    {#if chooserError}<p class="error" role="alert">{chooserError}</p>{/if}
    {#key editing}
      <TMDbGallery {imdb} {kind} art={editing} selected={editing==='poster'?selection.Poster:selection.Thumb}
        disabled={choosingOMDb} bind:saving={choosingTMDb} committed={(art,path)=>committed(art,path)}/>
    {/key}
  {/if}
</dialog>

<style>
  .artwork-row {padding-block:10px;align-items:center}
  .artwork-row + .artwork-row {border-top:1px solid var(--border)}
  .thumb {width:min(120px,31vw);aspect-ratio:16/9;object-fit:cover;border-radius:6px}
  .artwork-poster {width:64px;aspect-ratio:2/3;object-fit:cover;border-radius:6px}
  dialog {width:min(640px,calc(100% - 24px));max-height:80vh;overflow:auto}
</style>
