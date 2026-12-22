<script lang="ts">
  import { onMount } from 'svelte'
  import {
    House, Disc3, LibraryBig, ListVideo, Wrench, Settings, HardDrive, Server, Monitor,
    ArrowUpRight, ArrowRight, ChevronRight, RefreshCw, Film, ScanEye, Clock3,
    CircleAlert, Plus, Activity as Pulse, SlidersHorizontal
  } from '@lucide/svelte'
  import { request, describe, bytes, clockTime, type Job, type Config, type StorageInfo, type LibraryData, type LatestDisc } from './media'
  import Organizer from './Organizer.svelte'
  import { matchedFolder, type Tree } from './title-files'
  import { setupWorkflows } from './workflows.js'
  import forms from './workflows.html?raw'
  import Activity from './Activity.svelte'
  import Library from './Library.svelte'
  import LibraryIndex from './LibraryIndex.svelte'
  import Movies from './Movies.svelte'
  import Movie from './Movie.svelte'
  import Queue from './Queue.svelte'
  import Running from './Running.svelte'
  import Preferences from './Preferences.svelte'

  const nav = [
    {id:'home', label:'Home', icon:House},
    {id:'disc', label:'New disc', icon:Disc3},
    {id:'library', label:'Library', icon:LibraryBig},
    {id:'queue', label:'Queue', icon:ListVideo},
    {id:'tools', label:'Tools', icon:Wrench},
    {id:'settings', label:'Settings', icon:Settings}
  ]
  const shortcuts = [
    {id:'disc', label:'New disc', description:'Scan and rip titles', icon:Disc3},
    {id:'review', label:'Organize titles', description:'Preview and label raw files', icon:ScanEye},
    {id:'encode', label:'Compress', description:'Encode a raw movie', icon:Film}
  ]
  const pages: Record<string,string> = Object.fromEntries([...nav, ...shortcuts].map(n=>[n.id,n.label]))
  pages.manual = 'MakeMKV commands'
  pages.files = 'Library'
  pages.movie = 'Movie workspace'
  const toolPages = ['disc','manual','review','encode']
  let page = $state('home')
  let config = $state.raw<Config>()
  let storage = $state<StorageInfo>()
  let storageError = $state(false)
  let remoteStorage = $state<StorageInfo>()
  let remoteStorageError = $state('')
  let online = $state<boolean>()
  let jobs = $state.raw<Job[]>([])
  let active = $derived(jobs.find(j => !j.Finished && j.Status !== 'queued' && j.Status !== 'paused' && !j.CleaningUp))
  const current = $derived(active && describe(active))
  const used = $derived(storage ? 100*(1-storage.available/storage.total) : 0)
  const remoteUsed = $derived(remoteStorage ? 100*(1-remoteStorage.available/remoteStorage.total) : 0)
  let waiting = $derived(jobs.filter(j => j.Status === 'queued'))
  let held = $derived(jobs.filter(j => j.Status === 'paused' || j.CleaningUp))
  let finished = $derived(jobs.filter(j => j.Finished))
  let connected = $derived(online === undefined ? 'Connecting' : online ? 'Connected' : 'Disconnected')
  let rootName = $derived(config?.root.split('/').pop() || 'Media storage')
  let workflows: ReturnType<typeof setupWorkflows> | undefined
  let selectedPath = $state<string>()
  let activeNav = $derived(page==='review' && selectedPath?'library':['manual','encode','review'].includes(page) ? 'tools' : ['movie','files'].includes(page)?'library':page)
  let library = $state.raw<LibraryData>()
  let libraryError = $state('')
  let libraryVersion = 0
  const selectedMovie = $derived(library?.Movies.find(m=>m.Folder===selectedPath))
  let backTo = $state('')
  let backPage = $state('')
  let libraryKind = $state('movie')
  let libraryTree = $state<Tree>('compressed')
  let libraryQuery = $state('')
  let libraryLocalOnly = $state(false)
  let poll: number, generation = 0, storageGeneration = 0, remoteStorageGeneration = 0
  let refreshing = $state(false)
  let latest=$state.raw<LatestDisc>()
  let latestError=$state('')
  let reviewKind=$state('movie')
  let reviewFolders=$state<string[]>([])
  let reviewError=$state('')
  const discJobs=$derived(jobs.filter(j=>j.Media?.ScanID || (j.Media?.Kind==='scan' && j.Status==='completed')).map(j=>j.ID).sort().join(','))
  $effect(()=>{
    if(page!=='disc' || !online) return
    discJobs
    let stale=false
    request<LatestDisc>('/disc/latest').then(data=>{
      if(!stale) {latest=data; latestError=''}
    }).catch(err=>{if(!stale) latestError=err.message})
    return ()=>{stale=true}
  })
  $effect(()=>{
    if(page!=='review' || selectedPath) return
    let stale=false
    reviewFolders=[]
    reviewError=''
    request<{Folders:string[]}>('/files?dir=raw/'+reviewKind).then(data=>{
      if(!stale) reviewFolders=(data.Folders || []).filter(matchedFolder)
    }).catch(err=>{if(!stale) reviewError=err.message})
    return ()=>{stale=true}
  })

  async function readMovies() {
    const id = ++libraryVersion
    try {
      const list = await request<LibraryData>('/movies')
      if (id !== libraryVersion) return
      library = list
      libraryError = ''
    } catch (e) {
      if (id === libraryVersion) libraryError = (e as Error).message
    }
  }
  function openPage(key: string, path?: string) {
    if ((page==='movie' || page==='files') && toolPages.includes(key)) {
      backPage = page
      backTo = selectedPath||''
    } else if (!(toolPages.includes(page) && toolPages.includes(key))) {
      backPage = backTo = ''
    }
    page = Object.hasOwn(pages,key) ? key : 'home'
    selectedPath = path
    workflows?.(page,path)
    window.scrollTo(0,0)
    if (config && (page === 'home' || page === 'settings')) readStorage()
    if (page==='files' && (!path || path.split('/').length<4)) {
      libraryKind=path?.endsWith('/tv')?'tv':'movie'
      page='library'
    }
    if (['home','movie','library'].includes(page)) readMovies()
    if (config && page === 'queue') refresh()
  }
  function navigate(key: string, path?: string) {
    const scoped=['movie','files','review'].includes(key)
    if (page !== key || scoped) history.pushState(null,'','#'+key+(scoped && path?'/'+encodeURIComponent(path):''))
    openPage(key,path)
  }
  async function readStorage() {
    const id = ++storageGeneration
    void request<StorageInfo>('/storage').then(data => {
      if (id === storageGeneration) { storage = data; storageError = false }
    }, () => {
      if (id === storageGeneration) { storage = undefined; storageError = true }
    })
    const remoteId = ++remoteStorageGeneration
    void request<StorageInfo>('/storage?side=remote').then(data => {
      if (remoteId === remoteStorageGeneration) { remoteStorage = data; remoteStorageError = '' }
    }, (e: Error) => {
      if (remoteId === remoteStorageGeneration) { remoteStorage = undefined; remoteStorageError = e.message }
    })
  }
  async function refresh() {
    const id = ++generation
    clearTimeout(poll)
    try {
      const [data, settings] = await Promise.all([
        request<Job[]>('/tasks?details'), config && online ? config : request<Config>('/config')
      ])
      if (id !== generation) return
      if (!online || data[0]?.Status !== jobs[0]?.Status) readStorage()
      if (data.filter(j=>j.Finished).map(j=>j.ID).join() !== jobs.filter(j=>j.Finished).map(j=>j.ID).join()) readMovies()
      jobs = data
      config = settings
      online = true
      if (!workflows) {
        workflows = setupWorkflows(settings,refresh,navigate,readMovies,
          (path:string)=>library?.Movies.find(m=>m.Files[path])?.Files[path])
        workflows(page, selectedPath)
      }
    } catch (err) {
      if (id === generation) { online = false; console.error(err) }
    } finally {
      if (id === generation) poll = window.setTimeout(refresh, active ? 1000 : 3000)
    }
  }
  async function reload() {
    refreshing = true
    await Promise.all([readStorage(),readMovies(), refresh()])
    refreshing = false
  }
  onMount(() => {
    const route = () => {
      const [key,id] = location.hash.slice(1).split('/')
      if(['movie','files','review'].includes(key) && id) {
        try { openPage(key,decodeURIComponent(id)) } catch { openPage('library') }
      } else openPage(key)
    }
    route()
    refresh()
    const timer = window.setInterval(()=>{
      readStorage()
      if (['home','movie','library'].includes(page)) readMovies()
    },30000)
    window.addEventListener('popstate',route)
    window.addEventListener('focus',refresh)
    return () => {
      clearTimeout(poll)
      clearInterval(timer)
      window.removeEventListener('popstate',route)
      window.removeEventListener('focus',refresh)
    }
  })
</script>

<svelte:head><title>{pages[page]} · Media Manager</title></svelte:head>
{#snippet logo()}
  <button class="brand" onclick={() => navigate('home')}>
    <svg viewBox="0 0 36 36" width="35" height="35" fill="none" aria-hidden="true">
      <circle cx="18" cy="18" r="16" stroke="currentColor" stroke-width="3"/>
      <path d="M7 18a11 11 0 0 1 11-11m11 11a11 11 0 0 1-11 11" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"/>
      <path d="M15 12.5 24 18l-9 5.5z" fill="currentColor"/>
    </svg>
    Media Manager
  </button>
{/snippet}

<aside>
  {@render logo()}
  <nav aria-label="Main">
    {#each nav as item}
      <button class={item.id} aria-current={activeNav===item.id?'page':undefined} onclick={() => navigate(item.id)}>
        <item.icon size={20}/>{item.label}
        {#if item.id==='queue' && waiting.length}<span class="badge">{waiting.length}</span>{/if}
      </button>
    {/each}
  </nav>
  <div class="server">
    <Monitor size={22}/>
    <div class="grow"><strong>{config?.host || 'Media server'}</strong><small class={{live:online}}><i></i>{connected}</small></div>
  </div>
</aside>
<main class={{hasJob:!!active && page !== 'queue'}}>
  <div class="mobileTop">
    {@render logo()}
    <small class={{live:online}}><i></i>{connected}</small>
    <button class="icon" aria-label="Settings" onclick={() => navigate('settings')}><Settings size={20}/></button>
  </div>
  <header>
    <h1>{page==='home'?'Overview':pages[page]}</h1>
    <div class="headerActions">
      {#if page==='home' || page==='queue'}
        <button class="icon" aria-label="Refresh status" disabled={refreshing} onclick={reload}><RefreshCw size={17}/></button>
        <button class="primary" onclick={() => navigate('disc')}><Plus size={18}/>New disc</button>
      {:else if toolPages.includes(page)}
        <button onclick={() => navigate('tools')}><Wrench size={16}/>Tools</button>
      {/if}
    </div>
  </header>
  {#if online===false}
    <div role="alert" class="offline"><CircleAlert size={18}/>Connection lost. Showing the last update while reconnecting.</div>
  {/if}
  {#if libraryError && ['home','movie','library'].includes(page)}
    <div class="offline" role="alert">Library refresh failed: {libraryError}<button onclick={readMovies}>Retry</button></div>
  {/if}
  {#if backTo}<button class="link" onclick={()=>navigate(backPage,backTo)}>← {backPage==='movie'?'Back to movie':'Back to title files'}</button>{/if}
  {#if page==='review' && !backTo}<button class="link" onclick={()=>{libraryKind=selectedPath?.split('/')[1] || reviewKind;navigate('library')}}>← Back to Library</button>{/if}
  {#if page === 'home'}
    <div class="overview">
      <section class={['card hero',{idle:!active}]}>
        {#if active}
          <div class="line"><div class="eyebrow live"><Pulse size={16}/>Now processing</div>
            <button class="link" onclick={() => navigate('queue')}>{waiting.length} waiting <ArrowRight size={16}/></button>
          </div>
          <Running job={active}/>
        {:else}
          <div class="art" aria-hidden="true"><div class="record"></div></div>
          <div class="heroContent">
            <div class={['eyebrow',{live:online}]}><i></i>{online ? 'Queue idle' : connected}</div>
            <h2>{online ? 'Ready for a new job' : 'Media server'}</h2>
            <p>{online ? 'Scan a disc or choose a movie from your library.' : 'Waiting for a connection…'}</p>
            <button onclick={() => navigate('queue')}><ListVideo size={17}/>View queue<ArrowRight size={16}/></button>
          </div>
        {/if}
      </section>
      <section class="card disk">
        <div class="line"><h2>Storage</h2><HardDrive size={20}/></div>
        <div class="storage-volume">
          <div class="volume"><HardDrive size={15}/>{rootName}</div>
          {#if storage}
            <div class="space"><strong>{bytes(storage.available)}</strong> available</div>
            <progress class={{low:used > 90}} value={used} max="100" aria-label="Local storage used"></progress>
            <div class="line"><small>{used.toFixed(0)}% used</small><small>{bytes(storage.total)} total</small></div>
          {:else}
            <p>{storageError?'Storage unavailable. Check the server volume.':'Checking storage…'}</p>
          {/if}
        </div>
        <div class="storage-volume">
          <div class="volume"><Server size={15}/>Jellyfin</div>
          {#if remoteStorage}
            <div class="space"><strong>{bytes(remoteStorage.available)}</strong> available</div>
            <progress class={{low:remoteUsed > 90}} value={remoteUsed} max="100" aria-label="Jellyfin storage used"></progress>
            <div class="line"><small>{remoteUsed.toFixed(0)}% used</small><small>{bytes(remoteStorage.total)} total</small></div>
          {:else}
            <p>{remoteStorageError || 'Checking Jellyfin storage…'}</p>
          {/if}
        </div>
      </section>
    </div>
    <h2 class="sectionTitle">Quick actions</h2>
    <div class="actions">
      {#each shortcuts as item}
        <button class={'card action '+item.id} onclick={() => navigate(item.id)}>
          <span class="tile"><item.icon size={22}/></span>
          <span class="grow"><strong>{item.label}</strong><small>{item.description}</small></span>
          <ArrowUpRight size={17}/>
        </button>
      {/each}
    </div>
    {#if library}<Movies {library} {jobs} {navigate}/>{/if}
    <section class="card recent">
      <div class="line"><h2>Recent activity</h2><button class="link" onclick={() => navigate('queue')}>View queue <ArrowRight size={16}/></button></div>
      {#if finished.length}
        <Activity jobs={finished.slice(0,5)}/>
      {:else}
        <div class="empty"><Clock3 size={24}/><strong>No recent activity</strong><small>Finished jobs will appear here.</small></div>
      {/if}
    </section>
  {:else if page==='queue'}
    <Queue {active} {waiting} {held} history={finished} {refresh}/>
  {:else if page==='library'}
    <LibraryIndex {library} {jobs} {navigate} reload={readMovies} bind:kind={libraryKind} bind:tree={libraryTree} bind:query={libraryQuery} bind:localOnly={libraryLocalOnly}/>
  {:else if page==='movie'}
    {#if selectedMovie && library}
      {#key selectedMovie.Folder}
        <Movie movie={selectedMovie} initialTree={libraryTree} online={library.Online && !!online && !libraryError} {jobs} {navigate} reload={readMovies}/>
      {/key}
    {:else}<p>{library?'Movie not found.':'Loading movie…'}</p>{/if}
  {:else if page==='files'}
    {#key selectedPath}<Library {navigate} {jobs} initialPath={selectedPath}/>{/key}
  {:else if page==='tools'}
    <section class="card">
      {#each [...shortcuts, {id:'manual', label:'MakeMKV commands', description:'Discover drives, scan or rip a title', icon:SlidersHorizontal}] as tool}
        <button class="file" onclick={() => navigate(tool.id)}>
          <tool.icon size={21}/><span class="grow"><strong>{tool.label}</strong><small>{tool.description}</small></span><ChevronRight size={17}/>
        </button>
      {/each}
    </section>
  {:else if page==='settings' && config}
    <section class="card">
      <h2>Server</h2>
      <dl>
        <dt>Host</dt><dd>{config.host} · {connected}</dd>
        <dt>Media root</dt><dd>{config.root}</dd>
        <dt>Available space</dt><dd>{storage?bytes(storage.available):'Unavailable'}</dd>
        <dt>Jellyfin available space</dt><dd>{remoteStorage?bytes(remoteStorage.available):'Unavailable'}</dd>
        <dt>MakeMKV</dt><dd>{config.live?'Optical drive and replay':'Replay only'}</dd>
      </dl>
    </section>
    <Preferences onSaved={()=>{readMovies();readStorage()}}/>
  {/if}
  <div class="card workflow" hidden={!toolPages.includes(page) || page==='review' || !config}>
    {@html forms}
  </div>
  {#if page==='review'}
    {#if selectedPath}
      {#key selectedPath}<Organizer root={selectedPath} {jobs} {navigate} reload={readMovies}/>{/key}
    {:else}
      <section class="card workflow">
        <label>Library<select bind:value={reviewKind}><option value="movie">Movies</option><option value="tv">TV shows</option></select></label>
        {#each reviewFolders as folder}
          <button class="file" onclick={()=>navigate('review',`raw/${reviewKind}/${folder}`)}><span class="grow">{folder.split(' [imdbid-')[0]}</span><ChevronRight size={16}/></button>
        {:else}<p>{reviewError || 'No matched local folders found.'}</p>{/each}
      </section>
    {/if}
  {:else if page==='disc'}
    {#if latestError}<p class="error">Couldn’t load the last disc: {latestError}</p>{/if}
    {#if latest?.Dir}
      {#key `${latest.ScanID}/${latest.Dir}`}
        <Organizer root={latest.Dir.split('/').slice(0,3).join('/')} disc={latest} {jobs} {navigate} reload={readMovies}/>
      {/key}
    {/if}
  {/if}
  {#if !config && page!=='home' && online!==false}<p>Connecting to the media server…</p>{/if}
  {#if active && current && page!=='queue'}
    <button class="now" onclick={() => navigate('queue')}>
      <Pulse size={20}/>
      <span class="grow"><strong>{current.title}</strong><small>{current.action} · {waiting.length} waiting</small></span>
      <span class="miniProgress"><progress value={active.Percent} max="100" aria-label="Current job"></progress></span>
      <b>{Math.floor(active.Percent)}%</b>
      {#if active.RemainingSeconds}<small>{clockTime(active.RemainingSeconds)} left</small>{/if}
      <ChevronRight size={18}/>
    </button>
  {/if}
</main>
