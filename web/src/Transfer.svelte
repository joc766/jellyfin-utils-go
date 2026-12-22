<script lang="ts">
  import { ArrowDownToLine, Check, ChevronDown, ChevronRight, Folder, HardDrive, Info, ListFilter, RefreshCw, Search, Server, Upload } from '@lucide/svelte'
  import { tick, untrack } from 'svelte'
  import { bytes, fileStatus, folderTransferGroups, request, titleJobs, type Job, type MovieFile } from './media'
  import { artwork, basename, dirname, fileLabel, filenameOrder, matchesFileJob, missingVideo, nextFileAction, titleFiles, descriptors, findTitle, reviewable, type Entry, trees, versionName, video,
    scoreLabel, isLocalSource, versionPath, type FileVersion, type Inventory, type Preview, type TitleFile, type Tree } from './title-files'
  import FileInfo from './FileInfo.svelte'
  import QualityTest from './QualityTest.svelte'
  import RemoveFile from './RemoveFile.svelte'
  import RemoveFolder from './RemoveFolder.svelte'
  import TransferProgress from './TransferProgress.svelte'
  import VersionTag from './VersionTag.svelte'
  import RawSource from './RawSource.svelte'

  let {folder,jobs,navigate,library='movie',initialTree='compressed',records=[],onChange}:{
    folder:string;jobs:Job[];navigate:(page:string,path?:string)=>void
    library?:string;initialTree?:Tree;records?:MovieFile[];onChange?:()=>void
  }=$props()

  let localTitle=$state.raw<Entry>()
  let remoteTitle=$state.raw<Entry>()
  let ready=$state(false)
  let inventories=$state.raw<Inventory[]>([])
  let loading=$state(true)
  let refreshing=$state(0)
  let folderRevision=$state(0)
  let busy=$state(false)
  let notice=$state('')
  let error=$state('')
  let filter=$state('')
  let missingOnly=$state(false)
  let tree=$state<Tree>()
  type Side='local'|'remote'
  let selected=$state<{id:string;side:Side;tree:Tree;path:string;revision:string}>()
  let cleanupTree=$state<Tree>()
  let editor=$state<{key:string;name:string;replaceRevision:string}>()
  let uploadName=$state<HTMLInputElement>()

  const related=$derived(titleJobs(jobs,library,folder,localTitle?.RawFolder,localTitle?.CompressedFolder,
    remoteTitle?.RawFolder,remoteTitle?.CompressedFolder))
  const transfers=$derived(related.filter(job=>job.Media?.Kind==='transfer' || job.Media?.Kind==='download'))
  const liveJobs=$derived(related.filter(job=>!job.Finished))
  const completion=$derived(related.filter(job=>job.Finished).map(job=>job.ID).join(','))
  const transferCompletion=$derived(transfers.filter(job=>job.Finished).map(job=>job.ID).join(','))
  const batches=$derived(folderTransferGroups(transfers))
  const files=$derived(titleFiles(inventories,records,related))
  const activeTree=$derived(tree ?? initialTree)
  const rawSources=$derived([...new Set(files.flatMap(row=>row.raw && isLocalSource(row.raw)?[row.raw]:[]))])
  const references=$derived(rawSources.filter(raw=>records.find(record=>record.Raw===versionPath(raw))?.Source!=='dvd' &&
    (!raw.local?.Tag?.Height || (raw.local.Tag.Height>=720 && raw.local.Tag.Height<=1080))))
  const organizers=$derived([...new Map(files.filter(row=>row.raw && reviewable(row.raw))
    .map(row=>[row.raw,row])).values()])
  const pending=$derived(organizers.filter(row=>nextFileAction(row)==='review').length)
  const compressedAvailable=$derived(inventories.some(i=>i.tree==='compressed' && i.plan && !i.plan.LocalError))
  const canFilter=$derived(inventories.some(i=>i.plan && !i.plan.RemoteError && !i.plan.LocalError))
  const cleanupOptions=$derived(inventories.filter(i=>i.plan && !i.plan.LocalError &&
    (i.plan.Files.some(file=>!file.CachedPoster && !file.CachedBackdrop) ||
      (i.tree==='raw'?localTitle?.RawFolder:localTitle?.CompressedFolder))))
  const cleanup=$derived(cleanupOptions.find(i=>i.tree===(cleanupTree ?? activeTree)) ?? cleanupOptions[0])
  const missingVersions=(row:TitleFile)=>[row.compressed,row.raw].filter((v):v is FileVersion=>!!v && missingVideo(v))
  const treeFiles=$derived(files.filter(row=>!!row[activeTree]))
  const visible=$derived(treeFiles.filter(row=>{
    const names=[fileLabel(row),row.name,row.rawSource?.name,row.raw?.remote?.Name,row.compressed?.name,row.compressed?.remote?.Name,
      ...[row.raw,row.compressed].flatMap(v=>[v?.local,v?.remote].map(f=>f?.Tag?.Height?`${f.Tag.Height}p`:''))]
    return names.some(name=>name?.toLowerCase().includes(filter.trim().toLowerCase())) &&
      (!missingOnly || missingVersions(row).length>0)
  }))
  const groups=$derived([...new Set(visible.map(row=>library==='tv'?dirname(row.name):''))]
    .sort(filenameOrder.compare).map(dir=>({dir,rows:visible.filter(row=>library==='movie' || dirname(row.name)===dir)})))

  $effect(()=>{
    const name=folder
    const kind=library
    transferCompletion
    folderRevision
    if(untrack(()=>/^(Upload queued:|Download queued:|\d+ uploads queued\.)/.test(notice))) notice=''
    let stale=false
    const find=(side:string)=>request<Entry[]>(`/library/titles?side=${side}&kind=${kind}`)
      .then(titles=>findTitle(titles,name)).catch(()=>undefined)
    Promise.all([find('local'),find('remote')]).then(([local,remote])=>{
      if(stale) return
      localTitle=local
      remoteTitle=remote
      ready=true
    })
    return ()=>{stale=true}
  })

  $effect(()=>{
    if(!ready) return
    const name=folder
    const kind=library
    const roots=descriptors(kind,name,localTitle,remoteTitle)
    completion
    refreshing
    let stale=false
    let timer:number
    loading=true
    async function compare() {
      const checked=await Promise.all(roots.map(async (inventory):Promise<Inventory>=>{
        try {
          const plan=await request<Preview>('/movies/transfer/preview','POST',{
            folder:inventory.localFolder,remoteFolder:inventory.remoteFolder,library:kind,tree:inventory.tree,compareCopies:true
          })
          return {...inventory,plan}
        } catch(e) { return {...inventory,error:(e as Error).message} }
      }))
      if(stale) return
      inventories=checked
      if(!tree) {
        const populated=trees.filter(tree=>checked.some(item=>item.tree===tree &&
          [...(item.plan?.Files ?? []),...(item.plan?.Existing ?? [])].some(file=>!file.CachedPoster && !file.CachedBackdrop)))
        tree=populated.includes(initialTree)?initialTree:populated[0] ?? initialTree
      }
      loading=false
      if(checked.some(i=>i.plan?.Renamed?.some(copy=>copy.Checking))) timer=window.setTimeout(compare,5000)
    }
    void compare()
    return ()=>{stale=true;clearTimeout(timer)}
  })

  function fileJobs(row:TitleFile) {
    return related.filter(job=>{
      if(row.compressed && (job.Media?.Options || job.Media?.Kind==='vmaf')) {
        return job.Media.Output===versionPath(row.compressed)
      }
      if(row.raw && (job.Media?.Options || job.Media?.Kind==='vmaf') &&
        files.some(other=>other.compressed && job.Media?.Output===versionPath(other.compressed))) return false
      return (row.raw && matchesFileJob(job,row.raw)) || (row.compressed && matchesFileJob(job,row.compressed))
    })
  }
  const localPath=(v:FileVersion)=>`${v.inventory.localRoot}/${v.name}`
  const remotePath=(v:FileVersion)=>`${v.inventory.remoteRoot}/${v.remote?.Name ?? v.name}`
  const sides=['local','remote'] as const
  const site={local:'Local drive',remote:'Jellyfin'}
  const copyPath=(v:FileVersion,side:Side)=>side==='local'?localPath(v):remotePath(v)
  function inspect(row:TitleFile,side:Side,v:FileVersion) {
    const file=v[side]
    if(!file) return
    selected={id:row.id,side,tree:v.inventory.tree,path:copyPath(v,side),revision:file.Revision}
  }
  function inspectSource(row:TitleFile) {
    const raw=row.raw
    if(!raw) return
    selectTree('raw')
    filter=''
    missingOnly=false
    inspect(row,raw.local?'local':'remote',raw)
  }
  function selectTree(next:Tree) {
    tree=next
    cleanupTree=undefined
    editor=undefined
    closeInfo()
  }
  function closeInfo() {selected=undefined}
  let queuedTest=$state<number>()
  $effect(()=>{
    if(queuedTest && related.some(job=>job.ID===queuedTest)) queuedTest=undefined
  })
  const current=$derived(selected && files.find(row=>row.id===selected?.id)?.[selected.tree])
  $effect(()=>{
    if(selected && (!current || !visible.some(row=>row.id===selected?.id) ||
      current[selected.side]?.Revision!==selected.revision || copyPath(current,selected.side)!==selected.path)) closeInfo()
  })
  function copyStatus(v:FileVersion) {
    if(!v.local || !v.remote) return ''
    if(v.check?.Verified) return 'Verified'
    if(v.check?.Checking) return 'Verifying…'
    if(v.local.Bytes!==v.remote.Bytes) return 'Different size'
    return v.check?'Contents differ':'Not verified'
  }
  const canUpload=(i:Inventory)=>!!i.plan && !i.plan.LocalError && !i.plan.RemoteError
  const canDownload=(v:FileVersion)=>!!v.remote && !v.check?.Verified && !v.inventory.plan?.LocalError &&
    !v.inventory.plan?.Files.some(file=>file.Name===v.remote?.Name && !file.CachedPoster && !file.CachedBackdrop) &&
    (video(v.remote.Name) || artwork(v.remote.Name))
  const editorTarget=(v:FileVersion,name:string)=>[dirname(v.name),name.trim()].filter(Boolean).join('/')
  const existing=(v:FileVersion,name:string)=>v.inventory.plan?.Existing.find(file=>file.Name===editorTarget(v,name))
  const encode=(v:FileVersion)=>navigate('encode',localPath(v))

  async function send(inventory:Inventory, files:{name:string;destinationName:string;replaceRevision?:string}[],batchName?:string) {
    if(!inventory.plan || !canUpload(inventory) || loading || busy || !files.length) return
    busy=true
    error=''
    try {
      await request('/movies/transfer','POST',{
        folder:inventory.localFolder,remoteFolder:inventory.remoteFolder,library,tree:inventory.tree,
        fingerprint:inventory.plan.Fingerprint,files,batchName
      })
      notice=files.length===1?`Upload queued: ${files[0].name}`:`${files.length} uploads queued.`
      editor=undefined
    } catch(e) { error=(e as Error).message }
    finally { busy=false }
  }

  async function editUpload(v:FileVersion) {
    const fromSheet=!!selected
    closeInfo()
    editor={key:localPath(v),name:basename(v.remote?.Name ?? v.name),replaceRevision:''}
    await tick()
    if(fromSheet) uploadName?.focus({preventScroll:true})
    uploadName?.scrollIntoView({block:'center'})
  }
  function sendFile(v:FileVersion) {
    if(!editor || editor.key!==localPath(v) || !editor.name.trim()) return
    const other=existing(v,editor.name)
    if(other && (editor.replaceRevision!==other.Revision || !confirm(`Replace the remote file ${other.Name}?`))) return
    void send(v.inventory,[{name:v.name,destinationName:editor.name.trim(),replaceRevision:other?.Revision}])
  }
  function folderFiles(tree:Tree,dir:string) {
    const inventory=inventories.find(i=>i.tree===tree)
    if(!inventory || !canUpload(inventory)) return []
    return [...new Set(files.flatMap(row=>{
      const v=row[tree]
      if(!v?.local || v.local.ReadOnly || v.remote || (library==='tv' && dirname(v.name)!==dir) ||
        liveJobs.some(job=>matchesFileJob(job,v))) return []
      return [v]
    }))].sort((a,b)=>filenameOrder.compare(a.name,b.name))
  }
  function sendFolder(versions:FileVersion[],dir:string) {
    const inventory=versions[0]?.inventory
    if(!inventory) return
    if(versions.length>64) {
      error='The queue accepts up to 64 files at once. Upload smaller folders or individual files.'
      return
    }
    const label=versionName[inventory.tree]
    if(!confirm(`Queue ${versions.length} ${label.toLowerCase()} ${versions.length===1?'file':'files'} for upload? Existing remote files will be skipped.`)) return
    void send(inventory,versions.map(v=>({name:v.name,destinationName:basename(v.name)})),
      [folder,dir,inventory.tree].filter(Boolean).join(' · '))
  }
  async function download(v:FileVersion) {
    if(busy || loading || !canDownload(v) || !v.remote) return
    closeInfo()
    busy=true
    error=''
    try {
      await request('/remote/download','POST',{
        path:remotePath(v),localPath:`${v.inventory.localRoot}/${v.remote.Name}`,revision:v.remote.Revision
      })
      notice=`Download queued: ${v.remote.Name}`
    } catch(e) { error=(e as Error).message }
    finally { busy=false }
  }
  function removed(name:string) {
    closeInfo()
    editor=undefined
    notice=`Deleted ${name}`
    refreshing++
    onChange?.()
  }
  function folderRemoved(wholeTitle:boolean) {
    notice=wholeTitle?'Deleted the entire local title':`Deleted local ${cleanup?.tree} folder`
    folderRevision++
    refreshing++
    onChange?.()
  }
</script>

<section class="card transfer" id="title-files">
  <div class="line">
    <h2>Files <span class="count">{treeFiles.length}</span></h2>
    <div class="line header-actions">
      {#if liveJobs.length}<button class="link" onclick={()=>navigate('queue')}>View Queue</button>{/if}
      <button class="icon" disabled={loading || busy} aria-label="Refresh file comparison" title="Refresh file comparison"
        onclick={()=>{editor=undefined;refreshing++}}><RefreshCw size={18}/></button>
    </div>
  </div>
  <div class="segments file-trees" role="group" aria-label="Title file version">
    {#each trees as version (version)}
      <button aria-pressed={activeTree===version} onclick={()=>selectTree(version)}>{versionName[version]}</button>
    {/each}
  </div>
  {#if organizers.length && (activeTree==='raw' || pending)}
    <div class="line wrap">
      <button class={{primary:pending>0}} onclick={()=>navigate('review',organizers[0].raw!.inventory.localRoot)}>Organize titles</button>
      <small>{pending?`${pending} to review`:'Edit saved labels'}</small>
    </div>
  {/if}
  {#each batches as batch (batch.id)}
    <TransferProgress jobs={batch.files} name={batch.name.replace(`${folder} · `,'')} showFiles/>
  {/each}
  {#if inventories.length}
    <div class="filters">
      <label class="search"><Search size={16}/><input type="search" placeholder="Find files" aria-label="Filter title filenames" bind:value={filter}/></label>
      <button aria-pressed={missingOnly} disabled={!canFilter && !missingOnly} onclick={()=>missingOnly=!missingOnly}>
        {#if missingOnly}<Check size={16}/>{:else}<ListFilter size={16}/>{/if}Not on Jellyfin
      </button>
    </div>
  {/if}
  {#if notice}<p role="status">{notice}</p>{/if}
  {#if queuedTest}<p role="status">VMAF queued · #{queuedTest}</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#each inventories as inventory (inventory.tree)}
    {#if inventory.error || inventory.plan?.LocalError || inventory.plan?.RemoteError}
      <p class="error">{versionName[inventory.tree]} · {inventory.error || inventory.plan?.LocalError || inventory.plan?.RemoteError}</p>
    {/if}
  {/each}
  {#each groups as {dir,rows} (dir)}
    {const readyFiles=$derived(folderFiles(activeTree,dir))}
    {#if dir || readyFiles.length}
      <div class="folder line wrap">
        <h3><Folder size={16}/>{dir || (library==='tv'?'Other files':'Title folder')}</h3>
        {#if readyFiles.length}
          <details class="folder-actions">
            <summary>Upload folder <ChevronDown size={14}/></summary>
            <div class="line wrap">
              <button disabled={loading || busy} onclick={()=>sendFolder(readyFiles,dir)}>{versionName[activeTree]} ({readyFiles.length})</button>
            </div>
          </details>
        {/if}
      </div>
    {/if}
    {#each rows as row (row.id)}
      {const versions=$derived([row.raw,row.compressed].filter((v):v is FileVersion=>!!v))}
      {const missing=$derived(missingVersions(row))}
      {const preferred=$derived((missingOnly?missing[0]:undefined) ?? row.compressed ?? row.raw!)}
      {const history=$derived(fileJobs(row))}
      {const working=$derived(history.filter(job=>!job.Finished))}
      {const failed=$derived(history.find(job=>job.Finished))}
      {const next=$derived(nextFileAction(row))}
      {const action=$derived(missingOnly && next!=='review' && next!=='compress'?'upload':next)}
      {const record=$derived(row.record)}
      {const sourceRaw=$derived(row.rawSource ?? row.raw)}
      {const sourceCard=$derived(row.rawSource && files.find(file=>file.raw===row.rawSource))}
      {const editingVersion=$derived(versions.find(v=>editor?.key===localPath(v)))}
      <article class={['transfer-row',{running:working.some(job=>job.Status==='running')}]}>
        <div class="description">
          <strong>{fileLabel(row)}</strong>
          <div class="locations">
            {#each sides as side (side)}
              {const copies=$derived(versions.filter(v=>v[side]))}
              {const unavailable=$derived(versions.some(v=>side==='local'?v.inventory.plan?.LocalError:v.inventory.plan?.RemoteError) ||
                inventories.some(i=>i.error))}
              <button type="button" class="location" disabled={!copies.length} aria-haspopup="dialog"
                aria-label={`${site[side]} · ${fileLabel(row)}${copies.length?'':unavailable?' · Unavailable':' · No copy'}`}
                onclick={()=>inspect(row,side,preferred[side]?preferred:copies[0])}>
                <span class="site">{#if side==='local'}<HardDrive size={14}/>{:else}<Server size={14}/>{/if}{site[side]}
                  {#if copies.length}<Info size={14}/>{/if}
                </span>
                {#each copies as v (v.inventory.tree)}
                   {const status=$derived(side==='remote'?copyStatus(v):'')}
                   {const tag=$derived(v[side]?.Tag)}
                   {const resolution=$derived(tag?.Height?`${tag.Height}p`:'')}
                   <span class="copy">
                     <span><span class="version">{[versionName[v.inventory.tree],tag?.Version].filter(Boolean).join(' · ')}</span><span class="separator"> · </span><span class="metrics">{resolution && resolution!==tag?.Version?`${resolution} · `:''}{bytes(v[side]!.Bytes)}</span></span>
                    {#if side==='local' && v.local?.VMAF?.length}
                      <span class="verified">{scoreLabel(v.local.VMAF[0])}</span>
                    {/if}
                    {#if status}<span class={['copy-status',{verified:status==='Verified',warning:status==='Different size' || status==='Contents differ'}]}>
                      {#if status==='Verified'}<Check size={13}/>{/if}{status}
                    </span>{/if}
                  </span>
                {:else}
                  <span class="copy">{unavailable?'Couldn’t check':'No copy'}</span>
                {/each}
              </button>
            {/each}
          </div>
          {#if missing.length}
            <small class="warning">{[...missing].reverse().map(v=>versionName[v.inventory.tree]).join(' and ')} not on Jellyfin</small>
          {/if}
          {#if record && fileStatus(record).endsWith('changed')}<small class="warning">{fileStatus(record)}</small>{/if}
          {#if !working.length && failed && ['failed','interrupted','cancelled'].includes(failed.Status)}
            <small class="warning" title={failed.ErrMsg}>Last job {failed.Status}</small>
          {/if}
        </div>
        <div class="actions-row">
          {#if working.length}
            <TransferProgress jobs={working} name={fileLabel(row)}/>
          {:else if action==='review' && row.raw}
            <small class="warning">Needs review</small>
          {:else if action==='compress' && row.raw && compressedAvailable}
            <button class="link task" disabled={loading} onclick={()=>encode(row.raw!)}>Compress</button>
          {:else if action==='upload'}
            <button class="link task" disabled={busy || loading} onclick={()=>editUpload(preferred)}><Upload size={16}/>Upload {preferred.inventory.tree}</button>
          {:else if action==='download' && canDownload(preferred)}
            <button class="link task" disabled={busy || loading} aria-label={`Download ${preferred.remote?.Name}`} onclick={()=>download(preferred)}>
              <ArrowDownToLine size={16}/>Download
            </button>
          {:else if action==='compare'}
            <button class="link task" onclick={()=>inspect(row,'local',preferred)}>Compare copies</button>
          {/if}
        </div>
        {#if selected?.id===row.id && current && current[selected.side]}
          {const side=$derived(selected.side)}
          {const v=$derived(current)}
          {const file=$derived(v[side]!)}
          {const opposite=$derived(side==='local'?'remote':'local')}
          <FileInfo {side} path={selected.path} title={fileLabel(row)} {file}
            close={()=>{if(selected?.id===row.id)closeInfo()}}
            lastEncode={side==='local' && v.inventory.tree==='raw'?record?.Options:undefined}>
            {#if side==='local' && !file.ReadOnly && video(v.name) && file.Tag?.Role!=='title' && !working.length}
              {#key selected.path}
                <VersionTag path={selected.path} {file} disabled={loading || busy}
                  onSaved={()=>{closeInfo();notice='Version tag saved.';refreshing++;onChange?.()}}/>
              {/key}
            {/if}
            {#if sourceCard}
              <button type="button" class="link source-link" title={row.rawSource?.name} aria-haspopup="dialog"
                onclick={()=>inspectSource(sourceCard)}>Source: {fileLabel(sourceCard)}{row.source==='assumed'?' (assumed)':''}<ChevronRight size={14}/></button>
            {/if}
            {#if side==='local' && v.inventory.tree==='compressed' && video(v.name)}
              {#if row.source==='recorded'}
                <small>Recorded raw source{sourceRaw?`: ${sourceRaw.name}`:' unavailable'}</small>
              {:else if !file.ReadOnly}
                {#key selected.path}
                  <RawSource {row} candidates={rawSources} disabled={loading || busy || !!working.length}
                    onSaved={()=>{closeInfo();notice='Raw source saved.';refreshing++}}/>
                {/key}
              {/if}
              <QualityTest output={selected.path} {file} paired={sourceRaw?.local?sourceRaw:undefined} {references}
                disabled={loading || busy || !!working.length || !!queuedTest}
                onQueued={id=>{queuedTest=id;closeInfo()}}/>
            {/if}
            {#if v[opposite]}
              <button class="comparison" onclick={()=>inspect(row,opposite,v)}>
                <span class="grow">{site[opposite]} · {bytes(v[opposite]!.Bytes)}</span>
                <span class={{verified:v.check?.Verified}}>{copyStatus(v)}</span>
                <ChevronRight size={16}/>
              </button>
            {/if}
            {#if side==='local' && v.inventory.tree==='raw' && record?.Origin && record.Origin!==record.Raw}
              <small>Ripped from {record.Origin.split('/').slice(3).join('/')}</small>
            {/if}
            {#if failed?.ErrMsg}<p class="error">{failed.ErrMsg}</p>{/if}
            {#if !working.length}
              <div class="copy-actions">
                {#if side==='local'}
                  {#if !file.ReadOnly && canUpload(v.inventory)}
                    <button disabled={loading || busy} onclick={()=>editUpload(v)}>
                      <Upload size={16}/>{v.remote?'Replace or rename on Jellyfin':'Upload to Jellyfin'}
                    </button>
                  {/if}
                  {#if sourceRaw?.local && !sourceRaw.local.ReadOnly && video(sourceRaw.name) && next!=='review' && compressedAvailable}
                    <button disabled={loading || busy} onclick={()=>encode(sourceRaw)}>{row.compressed?'Recompress':'Compress'}</button>
                  {/if}
                {:else if canDownload(v)}
                  <button disabled={busy || loading} onclick={()=>download(v)}><ArrowDownToLine size={16}/>Download to local drive</button>
                {/if}
                <RemoveFile {side} path={selected.path} revision={file.Revision}
                  buttonText={side==='local'?'Delete locally':'Delete from Jellyfin'}
                  otherCopy={(side==='local'?v.inventory.plan?.RemoteError:v.inventory.plan?.LocalError)?undefined:!!v.check?.Verified} onRemoved={removed}/>
              </div>
            {:else}
              <small>File in use · {working[0].Status}</small>
            {/if}
          </FileInfo>
        {/if}
        {#if editor && editingVersion}
          {const other=$derived(existing(editingVersion,editor.name))}
          <div class="upload-editor">
            <label>Remote filename <input bind:this={uploadName} bind:value={editor.name} oninput={()=>{if(editor)editor.replaceRevision=''}} disabled={busy}/></label>
            {#if other}
              <label class="replace"><input type="checkbox" checked={editor.replaceRevision===other.Revision}
                onchange={e=>{if(editor)editor.replaceRevision=e.currentTarget.checked?other.Revision:''}} disabled={busy}/>Replace this remote file</label>
            {/if}
            <div class="line wrap">
              <button class="primary" disabled={busy || loading || !editor.name.trim() || (!!other && editor.replaceRevision!==other.Revision)}
                onclick={()=>sendFile(editingVersion)}>Queue upload</button>
              <button class="link" onclick={()=>editor=undefined}>Cancel</button>
            </div>
          </div>
        {/if}
      </article>
    {/each}
  {:else}
    <p>{loading?'Checking local and Jellyfin files…':missingOnly?canFilter?'No matching local files missing from Jellyfin.':'Couldn’t check which local videos are missing.':filter?'No matching files.':`No ${activeTree} files found for this title.`}</p>
  {/each}
  {#if cleanup}
    <details class="cleanup-panel">
      <summary>Local folder cleanup <ChevronDown size={16}/></summary>
      {#if cleanupOptions.length>1}
        <div class="segments" aria-label="Folder to check">
          {#each cleanupOptions as option (option.tree)}
            <button aria-pressed={cleanup.tree===option.tree} onclick={()=>cleanupTree=option.tree}>{versionName[option.tree]}</button>
          {/each}
        </div>
      {/if}
      {#key cleanup.tree+cleanup.localFolder+cleanup.remoteFolder}
        <RemoveFolder kind={library} tree={cleanup.tree} folder={cleanup.localFolder} remoteFolder={cleanup.remoteFolder}
          disabled={busy || loading || !!liveJobs.length || !!cleanup.plan?.RemoteError}
          onRemoved={folderRemoved} onConflict={()=>refreshing++}/>
      {/key}
    </details>
  {/if}
</section>

<style>
  .file-trees {width:fit-content;margin:12px 0}
  .source-link {justify-content:flex-start;text-align:left;overflow-wrap:anywhere;white-space:normal}
  .source-link :global(svg) {flex:none}
  .header-actions {gap:4px}
  .filters {display:flex;gap:8px;flex-wrap:wrap;margin:12px 0 16px}
  .search {margin:0;flex:1 1 115px;min-width:0;padding:6px 10px;gap:7px}
  .search input {width:0}
  .filters button {padding:8px 10px;font-size:13px;gap:6px}
  .filters [aria-pressed=true] {border-color:var(--mint);color:var(--mint);background:var(--deep)}
  .folder {padding:4px 10px;min-height:44px;border-radius:8px;background:#222931;gap:4px;margin:12px 0 3px}
  h3,summary {display:flex;gap:6px;align-items:center}
  h3 {font-size:14px}
  summary {list-style:none;cursor:pointer;min-height:42px}
  summary::-webkit-details-marker {display:none}
  .folder-actions {margin-left:auto}
  .folder-actions summary {color:var(--mint);justify-content:end;font-size:13px}
  details[open] > summary :global(svg:last-child) {transform:rotate(180deg)}
  .folder-actions .line {gap:6px;padding-bottom:8px}
  .transfer-row {border-top:1px solid var(--border);padding:13px 0 5px;overflow-wrap:anywhere}
  .running {background:linear-gradient(90deg,#60e6bd0d,transparent);box-shadow:inset 3px 0 var(--mint);margin-left:-10px;padding-left:10px}
  .description strong {display:block;font-size:15px;line-height:1.4;letter-spacing:-.012em}
  .locations {display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:8px;margin:9px 0 4px}
  .location {display:flex;align-items:stretch;justify-content:start;flex-direction:column;gap:3px;padding:8px 10px;background:var(--bg);border:1px solid transparent;border-radius:9px;text-align:left;font-size:12px;font-weight:440;color:var(--sub);container-type:inline-size}
  .location:disabled {opacity:1;background:transparent;border-color:var(--border)}
  .site {display:flex;align-items:center;gap:5px;color:#d8e1ea;font-weight:600}
  .site :global(svg:nth-child(2)) {margin-left:auto;color:var(--sub)}
  .location:hover:not(:disabled) .site :global(svg:nth-child(2)) {color:var(--mint)}
  .location:disabled .site {color:var(--sub)}
  .copy {display:flex;gap:2px 7px;flex-wrap:wrap;line-height:1.4}
  .metrics {white-space:nowrap}
  .separator {margin-inline:3px}
  @container (max-width:205px) {
    .version {display:block;color:#c6cfda}
    .separator {display:none}
  }
  @container (max-width:112px) {
    .site {gap:3px;font-size:11px}
    .metrics {white-space:normal;font-size:11px}
  }
  .copy-status {display:inline-flex;align-items:center;gap:3px}
  .warning {color:#ffcf90}
  .verified {color:var(--mint)}
  .actions-row {display:flex;align-items:center;flex-wrap:wrap;gap:6px}
  .actions-row :global(details[open]) {flex-basis:100%}
  .task {min-height:44px;padding-inline:8px}
  .comparison {width:100%;justify-content:space-between;flex-wrap:wrap;font-size:13px;margin-block:10px}
  .copy-actions {display:grid;gap:8px;margin-top:14px}
  .copy-actions :global(button) {min-height:44px}
  .copy-actions :global(button.danger.link) {margin-top:6px}
  .upload-editor {padding:10px;background:var(--bg);border-radius:8px;margin:4px 0 8px}
  .upload-editor label {display:grid;gap:4px;font-size:13px}
  .upload-editor label > input:not([type=checkbox]) {width:100%;padding:7px;border:1px solid var(--border);background:var(--bg);border-radius:6px;font-size:16px}
  .upload-editor .replace {display:flex;gap:7px;align-items:center;color:#ffcf90;margin-top:8px}
  .upload-editor .line {margin-top:8px;justify-content:start}
  .cleanup-panel {border-top:1px solid var(--border);margin-top:16px;padding-top:6px}
  .cleanup-panel summary {justify-content:space-between;font-size:14px}
  .cleanup-panel .segments {width:fit-content}
  @media(min-width:820px) {
    .transfer-row {display:grid;grid-template-columns:minmax(0,1fr) auto;gap:8px 18px;align-items:center}
    .upload-editor,.transfer-row:has(:global(.actions-row details[open])) .actions-row {grid-column:1/-1}
    .actions-row {min-width:172px;justify-content:end}
  }
</style>
