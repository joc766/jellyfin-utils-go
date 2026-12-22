import { chromium } from 'playwright-core'
import assert from 'node:assert/strict'

// Run via TestPanelBrowser only, against its throwaway server.
const url = process.argv[2]
assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/)
const browser = await chromium.launch({channel:'chrome'})
const errors = []

async function client(width, height) {
  const page = await browser.newPage({viewport:{width,height}})
  page.setDefaultTimeout(10000)
  page.on('pageerror', e => errors.push(e.message))
  page.on('console', m => { if (m.type() === 'error') console.error(m.text()) })
  await page.route('**/storage?side=remote', route => route.fulfill({json:{total:2000000000000,available:1200000000000}}))
  await page.goto(url)
  await page.waitForSelector('.space strong')
  return page
}

async function fits(page) {
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), page.url())
}

async function order(page, expected) {
  await page.waitForFunction(ids => {
    const rows = Array.from(document.querySelectorAll('.waiting small'), el => Number(el.textContent.split('#').at(-1)))
    return rows.join() === ids.join()
  }, expected)
}

const titleDetailRoute='**/api/v1/library/title?*'
function titleDetail(route,{raw=[],compressed=[],rawFingerprint='raw',compressedFingerprint='compressed',empty=false}={}) {
  const query=new URL(route.request().url()).searchParams
  const kind=query.get('kind'), folder=query.get('folder')
  const inventories=['raw','compressed'].map(tree=>({
    tree,localFolder:folder,remoteFolder:folder,localPresent:!empty,remotePresent:true,
    fingerprint:tree==='raw'?rawFingerprint:compressedFingerprint
  }))
  const files=Object.entries({raw,compressed}).flatMap(([tree,rows])=>rows.map(([local,remote,check,source])=>{
    const name=(local ?? remote).Name
    const copy=file=>file && {...file,path:`${tree}/${kind}/${folder}/${file.Name}`}
    return {id:`${tree}/${name}`,tree,name,local:copy(local),remote:copy(remote),check,source}
  }))
  return route.fulfill({json:{kind,folder,inventories,files}})
}

try {
  const desktop = await client(1366,850)
  const shared=await browser.newPage({viewport:{width:320,height:800}})
  shared.setDefaultTimeout(10000)
  shared.on('pageerror', e=>errors.push(e.message))
  const sharedTitle='Shared source'
  const rawRoot=`raw/movie/${sharedTitle}`
  const compressedRoot=`compressed/movie/${sharedTitle}`
  const rawMain={Name:`${sharedTitle}.mkv`,Bytes:400,Revision:'main',Tag:{Role:'feature',Label:'Main feature'}}
  const alternate={Name:'Alternate.mkv',Bytes:300,Revision:'alternate',Tag:{Role:'video',Label:'Alternate'}}
  const original={Name:`${sharedTitle}.mp4`,Bytes:200,Revision:'original',Tag:{Role:'feature',Label:'Main feature'}}
  const twoPass={Name:`${sharedTitle} - two pass.mp4`,Bytes:100,Revision:'two-pass',Tag:{Role:'feature',Label:'Main feature',Version:'two pass'}}
  const output=`${compressedRoot}/${original.Name}`
  let rawChoice
  await shared.route('**/library/titles?*',route=>route.fulfill({json:
    route.request().url().includes('side=local')?[{Folder:sharedTitle,RawFolder:sharedTitle,CompressedFolder:sharedTitle}]:[]
  }))
  await shared.route(titleDetailRoute,route=>titleDetail(route,{
    raw:[[rawMain],[alternate]],
    compressed:[
      [original,undefined,undefined,rawChoice===undefined?{kind:'assumed',fileId:`raw/${rawMain.Name}`}:
        {kind:'selected',choice:rawChoice,fileId:rawChoice?`raw/${alternate.Name}`:undefined}],
      [twoPass,undefined,undefined,{kind:'recorded',fileId:`raw/${rawMain.Name}`}]
    ]
  }))
  await shared.route('**/media/info?*',route=>route.fulfill({json:{Bytes:200}}))
  await shared.route('**/library/raw-source',route=>{
    const body=route.request().postDataJSON()
    assert.equal(body.output,output)
    assert.equal(body.outputRevision,original.Revision)
    if(body.raw===`${rawRoot}/${alternate.Name}`) assert.equal(body.rawRevision,alternate.Revision)
    rawChoice=body.raw===null?undefined:body.raw
    return route.fulfill({status:204})
  })
  await shared.goto(`${url}/#files/${encodeURIComponent('local/'+compressedRoot)}`)
  const originalBox=shared.getByRole('button',{name:'Local drive · Main feature',exact:true})
  const taggedBox=shared.getByRole('button',{name:'Local drive · Main feature · two pass',exact:true})
  const sharedTabs=shared.getByRole('group',{name:'Title file version'})
  await taggedBox.waitFor()
  assert.equal(await shared.getByText('400 B',{exact:true}).count(),0)
  assert.equal(await shared.getByRole('button',{name:/^Source:/}).count(),0)
  await originalBox.click()
  const sourceSheet=shared.getByRole('dialog',{name:'Local drive · Main feature',exact:true})
  await sourceSheet.getByRole('button',{name:'Source: Main feature (assumed)',exact:true}).click()
  await sourceSheet.getByText(rawMain.Name,{exact:true}).waitFor()
  await sourceSheet.getByRole('button',{name:'Close file information'}).click()
  assert.equal(await sharedTabs.getByRole('button',{name:'Raw',exact:true}).getAttribute('aria-pressed'),'true')
  assert.equal(await shared.getByText('400 B',{exact:true}).count(),1)
  assert.equal(await taggedBox.count(),0)
  await sharedTabs.getByRole('button',{name:'Compressed',exact:true}).click()
  await originalBox.click()
  await sourceSheet.getByText('Raw source · Assumed',{exact:true}).click()
  await sourceSheet.getByLabel('Raw source',{exact:true}).selectOption(`${rawRoot}/${alternate.Name}`)
  await sourceSheet.getByRole('button',{name:'Save source'}).click()
  await shared.getByText('Raw source saved.',{exact:true}).waitFor()
  await taggedBox.click()
  const taggedSheet=shared.getByRole('dialog',{name:'Local drive · Main feature · two pass',exact:true})
  await taggedSheet.getByRole('button',{name:'Source: Main feature',exact:true}).waitFor()
  await taggedSheet.getByRole('button',{name:'Close file information'}).click()
  await originalBox.click()
  await sourceSheet.getByRole('button',{name:'Source: Alternate',exact:true}).waitFor()
  await sourceSheet.getByText('Raw source · Selected',{exact:true}).click()
  await sourceSheet.getByLabel('Raw source',{exact:true}).selectOption('none')
  await sourceSheet.getByRole('button',{name:'Save source'}).click()
  await originalBox.click()
  await sourceSheet.getByText('Raw source · None',{exact:true}).waitFor()
  assert.equal(await sourceSheet.getByRole('button',{name:/^Source:/}).count(),0)
  await sourceSheet.getByRole('button',{name:'Close file information'}).click()
  await originalBox.getByText('200 B',{exact:true}).waitFor()
  await fits(shared)
  await shared.close()
  await desktop.getByRole('progressbar',{name:'Local storage used'}).waitFor()
  await desktop.getByRole('progressbar',{name:'Jellyfin storage used'}).waitFor()
  await desktop.getByText('1.2 TB',{exact:true}).waitFor()
  await fits(desktop)
  const tv = await browser.newPage({viewport:{width:390,height:844}})
  tv.setDefaultTimeout(8000)
  tv.on('pageerror', e=>errors.push(e.message))
  const series='How I Met Your Mother (2005–2014) [imdbid-tt0460649]'
  const root=`raw/tv/${series}`
  const episodes=[10,11,12,13].map(n=>({Name:`Season 03/How I Met Your Mother S03E${n}.mkv`,Tag:{Role:'episode',Label:`S03E${n}`,Height:480},Bytes:1200000000,Modified:1700000000000,Revision:`rev${n}`}))
  const uploads=episodes.slice(0,3).map(({Name},i)=>({
    ID:i+1,Label:Name,Status:['running','queued','paused'][i],Percent:i?0:43,CanPause:true,Finished:false,
    Media:{Input:Name,Output:`server:/media/${root}/${Name}`,BrowsePath:`${root}/Season 03`,Kind:'transfer',BatchID:'test',BatchName:`${series} · Season 03 · raw`}
  }))
  let folderDeleted=false
  let localOnlyCleanup=false
  let encoded=false
  const encodedEpisode={Name:'Season 03/Episode Thirteen.mp4',Bytes:600000000,Revision:'encoded'}
  let encodedUploaded=false
  await tv.route('**/tasks?details',route=>route.fulfill({json:uploads}))
  await tv.route('**/library/titles?*',route=>route.fulfill({json:
    folderDeleted || (localOnlyCleanup && route.request().url().includes('side=remote'))?[]:[{Folder:series,RawFolder:series}]
  }))
  await tv.route(titleDetailRoute,route=>titleDetail(route,{
    raw:folderDeleted?[]:episodes.map((file,index)=>[file,index===0 && !localOnlyCleanup && uploads[0].Finished?file:undefined]),
    compressed:encoded?[[encodedEpisode,encodedUploaded?encodedEpisode:undefined,
      encodedUploaded?{Verified:true}:undefined,{kind:'recorded',fileId:`raw/${episodes[3].Name}`}]]:[],
    rawFingerprint:'season',compressedFingerprint:'compressed-season',empty:folderDeleted
  }))
  await tv.goto(`${url}/#files/${encodeURIComponent('local/'+root)}`)
  const running=tv.locator('.transfer-row.running')
  await running.locator('[role=progressbar][aria-valuenow="43"]').waitFor()
  assert.doesNotMatch(await running.innerText(),/Uploading|about|%/)
  await tv.getByRole('button',{name:'Not on Jellyfin'}).click()
  if(process.env.PANEL_SCREENSHOT) await tv.locator('#title-files').screenshot({path:process.env.PANEL_SCREENSHOT})
  for(const width of [320,390,768,1366]){
    await tv.setViewportSize({width,height:844})
    await fits(tv)
    assert.ok((await running.locator('.description').boundingBox()).width>=230)
    await running.locator('summary').click()
    await running.getByRole('button',{name:'Pause',exact:true}).waitFor()
    await fits(tv)
    await running.locator('summary').click()
  }
  uploads[0].Finished=true
  uploads[0].Status='completed'
  await tv.locator('.transfer-row').filter({hasText:'S03E10'}).waitFor({state:'detached'})
  assert.equal(await tv.locator('.transfer-row').count(),3)
  uploads.slice(1).forEach(job=>Object.assign(job,{Finished:true,Status:'cancelled'}))
  const episode13=tv.locator('.transfer-row').filter({hasText:'S03E13'})
  const tvTabs=tv.getByRole('group',{name:'Title file version'})
  await episode13.getByText('S03E13',{exact:true}).waitFor()
  await episode13.locator('.copy').filter({hasText:'Raw'}).getByText(/480p/).first().waitFor()
  await episode13.getByRole('button',{name:'Compress',exact:true}).waitFor()
  const encodeJob={ID:4,Label:'Compress episode',Status:'running',Finished:false,Percent:32,
    Media:{Input:`${root}/${episodes[3].Name}`,Output:`compressed/tv/${series}/${encodedEpisode.Name}`,Options:{}}}
  uploads.unshift(encodeJob)
  await episode13.getByRole('progressbar',{name:'Compressing'}).waitFor()
  episodes[3].Tag.Height=1080
  uploads.shift()
  uploads.push({...encodeJob,Status:'completed',Finished:true})
  encoded=true
  await tvTabs.getByRole('button',{name:'Compressed',exact:true}).click()
  await tv.getByRole('button',{name:'Not on Jellyfin'}).click()
  await episode13.getByRole('button',{name:'Upload compressed'}).click()
  assert.equal(await episode13.getByLabel('Remote filename').inputValue(),'Episode Thirteen.mp4')
  assert.equal(await tv.locator('.transfer-row').count(),1)
  await tv.route('**/movies/transfer',route=>{
    const body=route.request().postDataJSON()
    assert.equal(body.tree,'compressed')
    assert.equal(body.files[0].name,encodedEpisode.Name)
    uploads.unshift({ID:5,Label:'Upload episode',Status:'running',Finished:false,Percent:51,CanPause:true,
      Media:{Kind:'transfer',Input:encodedEpisode.Name,Output:`server:/media/compressed/tv/${series}/${encodedEpisode.Name}`,
        BrowsePath:`compressed/tv/${series}/Season 03`}})
    return route.fulfill({json:{ids:[5]}})
  })
  await episode13.getByRole('button',{name:'Queue upload'}).click()
  await episode13.getByRole('progressbar',{name:'Uploading'}).waitFor()
  encodedUploaded=true
  Object.assign(uploads[0],{Status:'completed',Finished:true})
  await episode13.getByText('Verified',{exact:true}).waitFor()
  await tv.route('**/media/info*',route=>route.fulfill({json:{Bytes:encodedEpisode.Bytes}}))
  await tv.route('**/vmaf',route=>{
    assert.deepEqual(route.request().postDataJSON(),{
      raw:encodeJob.Media.Input,rawRevision:'rev13',output:encodeJob.Media.Output,outputRevision:'encoded',full:false
    })
    uploads.unshift({ID:6,Label:`VMAF · sample · ${encodeJob.Media.Output}`,Status:'running',Finished:false,Percent:58,
      Media:{Input:encodeJob.Media.Input,Output:encodeJob.Media.Output,Kind:'vmaf'}})
    return route.fulfill({json:{ID:6}})
  })
  await tv.setViewportSize({width:320,height:740})
  const box13=episode13.getByRole('button',{name:'Local drive · S03E13'})
  await box13.click()
  const quality=tv.getByRole('dialog',{name:'Local drive · S03E13'})
  await quality.getByText('Video quality · VMAF').click()
  await quality.getByRole('button',{name:'Full title'}).click()
  await quality.getByText(/can take hours/).waitFor()
  await quality.getByRole('button',{name:'2 min sample'}).click()
  assert.ok(await quality.locator('.body').evaluate(el=>el.scrollWidth<=el.clientWidth))
  await quality.getByRole('button',{name:'Queue VMAF test'}).click()
  await episode13.getByRole('progressbar',{name:'Testing VMAF'}).waitFor()
  encodedEpisode.VMAF=[{Score:95.413,Full:false,Start:600,Duration:120,Frames:2877,Tested:1700000000000,
    Raw:encodeJob.Media.Input,Output:encodeJob.Media.Output,Model:'vmaf_v0.6.1',Width:1920,Height:1080}]
  Object.assign(uploads[0],{Status:'completed',Finished:true})
  await box13.getByText('VMAF 95.41 · Sample').waitFor()
  await box13.click()
  await quality.locator('summary').filter({hasText:'VMAF 95.41 · Sample'}).click()
  await quality.getByText(/00:10:00–00:12:00/).waitFor()
  await quality.getByRole('button',{name:'Close file information'}).click()
  uploads.shift()
  encoded=false
  encodedUploaded=false
  uploads.shift()
  await tvTabs.getByRole('button',{name:'Raw',exact:true}).click()
  await tv.getByRole('button',{name:'Not on Jellyfin'}).click()
  await tv.getByText('Local folder cleanup',{exact:true}).click()
  const folders=[root,`compressed/tv/${series}`]
  await tv.route('**/library/backup',route=>{
    assert.deepEqual(route.request().postDataJSON(),{kind:'tv',folder:series,remoteRaw:series,remoteCompressed:series,wholeTitle:true})
    return route.fulfill({json:localOnlyCleanup
      ? {Status:'local-only',Fingerprint:'unbacked-folder',Folders:folders}
      : {Status:'verified',Files:4,IgnoredFiles:1,Fingerprint:'verified-folder',Folders:folders}})
  })
  await tv.route('**/library/remove-folder',route=>{
    assert.deepEqual(route.request().postDataJSON(),localOnlyCleanup?{
      kind:'tv',folder:series,remoteRaw:series,remoteCompressed:series,wholeTitle:true,withoutBackup:true,fingerprint:'unbacked-folder',permanent:true
    }:{
      kind:'tv',folder:series,remoteRaw:series,remoteCompressed:series,wholeTitle:true,fingerprint:'verified-folder',permanent:true
    })
    folderDeleted=true
    return route.fulfill({status:204})
  })
  await tv.getByRole('button',{name:'Check Jellyfin'}).click()
  await tv.getByText('4 files verified on Jellyfin').waitFor()
  const removeFolder=tv.getByRole('button',{name:'Delete local title'})
  const folderDialog=tv.getByRole('dialog',{name:'Delete local title'})
  await removeFolder.click()
  await folderDialog.getByText('Local ignored files will be discarded without a backup.').waitFor()
  await fits(tv)
  await folderDialog.getByRole('button',{name:'Keep title'}).click()
  assert.equal(folderDeleted,false)
  await removeFolder.click()
  await folderDialog.getByRole('button',{name:'Delete permanently'}).click()
  await tv.getByText('Deleted the entire local title').waitFor()
  await tv.getByText('No matching local files missing from Jellyfin.').waitFor()
  assert.equal(await removeFolder.count(),0)
  folderDeleted=false
  localOnlyCleanup=true
  await tv.reload()
  await tv.getByText('Local folder cleanup',{exact:true}).click()
  await tv.getByRole('button',{name:'Check Jellyfin'}).click()
  await tv.getByRole('button',{name:'Delete unbacked title'}).click()
  await folderDialog.getByRole('heading',{name:'Delete the entire local title?'}).waitFor()
  assert.equal(await folderDialog.getByRole('listitem').count(),2)
  const deletePermanently=folderDialog.getByRole('button',{name:'Delete permanently'})
  assert.equal(await deletePermanently.isDisabled(),true)
  await folderDialog.getByRole('checkbox',{name:'I understand this title has no Jellyfin backup.'}).check()
  await deletePermanently.click()
  await tv.getByText('Deleted the entire local title').waitFor()
  assert.equal(folderDeleted,true)
  await tv.close()
  const phone = await client(390,844)
  const pendingScan = await phone.request.post(`${url}/movies/match`, {data:{
    folder:'Example (2001) [imdbid-tt1234567]', draft:true,
    scan:{Label:'Example',Source:'bd',Titles:{1:{Duration:'0:00:03'}}}
  }})
  assert.equal(pendingScan.status(),204)
  await phone.route('**/movies',async route=>{
    const response=await route.fetch()
    const library=await response.json()
    return route.fulfill({json:{...library,Movies:[
      ...library.Movies,
      {Title:'Dune',Year:'2021',Folder:'Dune (2021) [imdbid-tt1160419]',Files:{},Discs:{}}
    ]}})
  })
  await phone.reload()
  const needsAttention=phone.locator('.movieList')
  await needsAttention.getByText('Example',{exact:true}).waitFor()
  assert.equal(await needsAttention.getByText('Dune',{exact:true}).count(),0)
  await phone.unroute('**/movies')
  for (const width of [320,390,768,1024,390]) {
    await phone.setViewportSize({width,height:844})
    await fits(phone)
  }
  await phone.route(/\/library\/titles\?side=remote/, route=>route.fulfill({json:[
    {Folder:'Example (2001) [imdbid-tt1234567]',Raw:false,Compressed:true},
    {Folder:'Another movie (2000)',Raw:true,Compressed:false}
  ]}))
  let backupStatus='verified'
  await phone.route('**/library/backup', route=>{
    assert.equal(route.request().postDataJSON().folder,'Example (2001) [imdbid-tt1234567]')
    return route.fulfill({json:{Status:backupStatus,CheckedAt:1700000000000}})
  })
  let cachedPoster=false
  let cachedThumb=false
  let posterUploaded=false
  const posterPath='compressed/movie/Example (2001) [imdbid-tt1234567]/poster.jpg'
  await phone.route(/\/library\/titles\?side=local/, async route=>{
    const response=await route.fetch()
    const titles=await response.json()
    return route.fulfill({json:[
      ...titles.map(title=>title.Folder.includes('tt1234567') && cachedPoster ? {...title,HasPoster:true}:title),
      {Folder:'Legacy poster only [imdbid-tt1234555]',Compressed:true,ArtworkOnly:true}
    ]})
  })
  await phone.route('**/library/poster-status?*', route=>route.fulfill({json:
    new URL(route.request().url()).searchParams.get('art')==='thumb'
      ? {Fingerprint:'thumb-preview',Destination:posterPath.replace('poster.jpg','thumb.jpg')}
      : posterUploaded ? {Uploaded:true} : {Fingerprint:'poster-preview',Destination:posterPath,Replace:true}
  }))
  await phone.route('**/library/poster-upload', route=>{
    assert.deepEqual(route.request().postDataJSON(),{
      folder:'Example (2001) [imdbid-tt1234567]',kind:'movie',art:'poster',fingerprint:'poster-preview',replace:true
    })
    posterUploaded=true
    return route.fulfill({json:{taskID:100}})
  })
  await phone.route(titleDetailRoute,route=>titleDetail(route,{
    compressed:[[undefined,{Name:'Remote feature.mp4',Bytes:123,Modified:1700000000000,Revision:'remote-file'}],
      [undefined,{Name:'poster.jpg',Bytes:30,Modified:1700000000000,Revision:'poster'}]]
  }))
  await phone.route('**/library/poster', route=>{
    cachedPoster=true
    return route.fulfill({status:204})
  })
  const artwork = route=>route.fulfill({
    contentType:'image/png',
    body:Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQIHWP4z8DwHwAFgAI/ScLttAAAAABJRU5ErkJggg==','base64')
  })
  await phone.route('**/library/poster?imdb=tt1234567*', artwork)
  await phone.route(/\/tmdb\/selection\?imdb=tt1234567/, route=>route.fulfill({json:{
    Poster:'',HasPoster:cachedPoster,Thumb:cachedThumb?'/Wide.jpg':'',HasThumb:cachedThumb
  }}))
  await phone.route(/\/tmdb\/gallery\?/, route=>{
    if(route.request().method()==='POST') {
      assert.equal(new URL(route.request().url()).searchParams.get('art'),'thumb')
      cachedThumb=true
      return route.fulfill({status:204})
    }
    return route.fulfill({json:[{file_path:'/Wide.jpg',Width:1920,Height:1080}]})
  })
  await phone.route(/\/tmdb\/(?:thumbnail|artwork)\?/, artwork)
  await phone.click('nav .library')
  const local=phone.getByRole('region',{name:'Local titles'})
  const remote=phone.getByRole('region',{name:'Remote titles'})
  const libraryTabs=phone.getByRole('group',{name:'Library version'})
  await remote.getByRole('button',{name:/Example/}).waitFor()
  assert.equal(await remote.getByRole('button',{name:/Another movie/}).count(),0)
  await libraryTabs.getByRole('button',{name:'Raw',exact:true}).click()
  await local.getByRole('button',{name:/Example/}).first().waitFor()
  assert.equal(await local.getByRole('button',{name:/Legacy poster only/}).count(),0)
  await remote.getByRole('button',{name:/Another movie/}).waitFor()
  assert.equal(await remote.getByRole('button',{name:/Example/}).count(),0)
  const badge=local.getByRole('img',{name:'Verified remote backup'})
  await badge.waitFor()
  assert.equal(await remote.getByRole('img',{name:'Verified remote backup'}).count(),0)
  await fits(phone)
  backupStatus='different'
  await Promise.all([
    phone.waitForResponse(res=>res.url().endsWith('/library/backup')),
    phone.getByRole('button',{name:'Refresh library'}).click()
  ])
  await badge.waitFor({state:'hidden'})
  assert.equal(await phone.getByRole('button',{name:'Browse files',exact:true}).count(),0)
  assert.equal(await phone.getByRole('button',{name:'Choose poster'}).count(),0)
  // The card options menu holds file information and empty-title deletion.
  await phone.getByRole('button',{name:'Options for Example'}).click()
  const exampleOptions=phone.getByRole('dialog',{name:'Options for Example'})
  await exampleOptions.getByRole('button',{name:'File information'}).click()
  const exampleInfo=phone.getByRole('dialog',{name:'Local drive · Example'})
  await exampleInfo.getByRole('button',{name:'Close file information'}).click()
  const stale='Stale (2000) [imdbid-tt9999999]'
  let staleRemoved=false
  await phone.route('**/movies',async route=>{
    const response=await route.fetch()
    const library=await response.json()
    return route.fulfill({json:{...library,Movies:staleRemoved?library.Movies:[...library.Movies,
      {Title:'Stale',Year:'2000',Folder:stale,Files:{},Discs:{}}]}})
  })
  await phone.route('**/library/remove-empty',route=>{
    assert.deepEqual(route.request().postDataJSON(),{kind:'movie',folder:stale})
    staleRemoved=true
    return route.fulfill({status:204})
  })
  await phone.getByRole('button',{name:'Refresh library'}).click()
  const staleCard=local.locator('.movieCard').filter({hasText:'Stale'})
  await staleCard.waitFor()
  await phone.getByRole('button',{name:'Options for Stale'}).click()
  const staleOptions=phone.getByRole('dialog',{name:'Options for Stale'})
  assert.equal(await staleOptions.getByRole('button',{name:'File information'}).count(),0)
  await staleOptions.getByRole('button',{name:'Delete title…'}).click()
  const confirmDelete=phone.getByRole('dialog',{name:'Delete empty title'})
  await confirmDelete.getByRole('button',{name:'Keep title'}).click()
  assert.equal(staleRemoved,false)
  await phone.getByRole('button',{name:'Options for Stale'}).click()
  await staleOptions.getByRole('button',{name:'Delete title…'}).click()
  await confirmDelete.getByRole('button',{name:'Delete permanently'}).click()
  await staleCard.waitFor({state:'detached'})
  assert.equal(staleRemoved,true)
  await fits(phone)
  await phone.unroute('**/movies')
  await phone.unroute('**/library/remove-empty')
  await phone.getByRole('searchbox',{name:'Search library'}).fill('Example')
  await libraryTabs.getByRole('button',{name:'Compressed',exact:true}).click()
  await remote.locator('.movieCard').filter({hasText:'Example'}).click()
  await phone.getByRole('button',{name:'Choose poster',exact:true}).click()
  await phone.getByRole('button',{name:'Use OMDb image',exact:true}).click()
  await phone.getByAltText('Portrait poster').waitFor()
  assert.equal(await phone.locator('.movieHero img').count(),0)
  const uploadPoster=phone.getByRole('button',{name:'Upload poster to Jellyfin'})
  await uploadPoster.waitFor()
  assert.equal(posterUploaded,false)
  assert.equal(await phone.getByRole('checkbox',{name:/poster\.jpg/}).count(),0)
  await phone.getByRole('button',{name:'Choose thumb',exact:true}).click()
  await phone.getByRole('button',{name:'Browse TMDb thumbs'}).click()
  await phone.getByRole('button',{name:'Use thumb 1'}).click()
  const thumb=phone.getByAltText('Wide thumb')
  await thumb.waitFor()
  assert.ok((await thumb.boundingBox()).width<=120)
  await phone.getByAltText('Portrait poster').waitFor()
  await phone.getByRole('button',{name:'Upload thumb to Jellyfin'}).waitFor()
  assert.equal(await phone.getByRole('button',{name:'Browse TMDb backdrops'}).count(),0)
  await phone.getByRole('button',{name:'Download Remote feature.mp4'}).waitFor()
  const remoteFile=phone.locator('.transfer-row').filter({hasText:'Remote feature'})
  await remoteFile.locator('.location').filter({hasText:'Local drive'}).getByText('No copy',{exact:true}).waitFor()
  await remoteFile.locator('.location').filter({hasText:'Jellyfin'}).locator('.copy').filter({hasText:'Compressed'}).getByText('123 B',{exact:true}).waitFor()
  assert.equal(await remoteFile.getByRole('button',{name:/Actions for/}).count(),0)
  assert.ok(await remoteFile.getByRole('button',{name:/Local drive/}).isDisabled())
  assert.equal(await remoteFile.getByText('Remote feature.mp4',{exact:true}).count(),0)
  await phone.route(/\/media\/info\?.*side=remote/, route=>route.fulfill({json:{
    Bytes:123, Modified:1700000000000,
    Probe:{format:{bit_rate:'10000000'},streams:[
      {index:0,codec_type:'video',codec_name:'h264',bit_rate:'8250000'},
      {index:1,codec_type:'audio',codec_name:'ac3',bit_rate:'640000'}
    ]}
  }}))
  await remoteFile.getByRole('button',{name:'Jellyfin · Remote feature'}).click()
  const fileInfo=phone.getByRole('dialog',{name:'Jellyfin · Remote feature'})
  await fileInfo.getByText('Remote feature.mp4',{exact:true}).waitFor()
  await fileInfo.getByRole('button',{name:'Download to local drive'}).waitFor()
  assert.equal(await fileInfo.getByRole('group',{name:'File version'}).count(),0)
  await fileInfo.getByText('10 Mb/s',{exact:true}).waitFor()
  await fileInfo.locator('summary').filter({hasText:'Stream details'}).click()
  const videoBitrate=await phone.evaluate(()=>(8.25).toLocaleString())
  await fileInfo.locator('p').filter({hasText:'video · h264'}).filter({hasText:`${videoBitrate} Mb/s`}).waitFor()
  await fileInfo.locator('p').filter({hasText:'audio · ac3'}).filter({hasText:'640 kb/s'}).waitFor()
  await fileInfo.getByRole('button',{name:'Close file information'}).click()
  await phone.getByRole('button',{name:'Jellyfin · poster.jpg'}).click()
  await phone.getByRole('button',{name:'Delete from Jellyfin: poster.jpg'}).click()
  const deletion=phone.getByRole('dialog',{name:'Delete file'})
  await deletion.getByRole('button',{name:'Delete permanently'}).waitFor()
  await deletion.getByRole('button',{name:'Keep file'}).click()
  await phone.getByRole('button',{name:'Close file information'}).click()
  await fits(phone)
  await phone.getByRole('button',{name:'Back to Library'}).click()
  assert.equal(await phone.getByRole('searchbox',{name:'Search library'}).inputValue(),'Example')
  await remote.locator('.movieCard').filter({hasText:'Example'}).click()
  await uploadPoster.waitFor()
  phone.once('dialog', dialog=>dialog.dismiss())
  await uploadPoster.click()
  assert.equal(posterUploaded,false)
  phone.once('dialog', dialog=>dialog.accept())
  const titleURL=phone.url()
  await uploadPoster.click()
  await phone.getByText('Poster upload queued.').or(phone.getByText('Poster already on Jellyfin.')).waitFor()
  assert.equal(phone.url(),titleURL)
  await phone.click('nav .library')
  await phone.unroute(titleDetailRoute)
  await libraryTabs.getByRole('button',{name:'Raw',exact:true}).click()
  await local.locator('.movieCard').filter({hasText:'Example'}).click()
  await phone.getByText('Poster already on Jellyfin.').waitFor()
  assert.equal(await uploadPoster.count(),0)
  await phone.reload()
  await phone.waitForSelector('.movieHero:has-text("Example")')
  await fits(phone)
  assert.equal(await phone.getByRole('button',{name:'Review rip',exact:true}).count(),0)
  await phone.getByRole('button',{name:'Organize titles',exact:true}).click()
  await phone.waitForSelector('#reviewFiles article')
  await fits(phone)
  await phone.getByRole('button',{name:'Show frame',exact:true}).click()
  await phone.waitForFunction(()=>document.querySelector('#reviewFiles img')?.naturalWidth>0)
  await phone.getByRole('button',{name:'Close preview',exact:true}).click()
  await phone.selectOption('#reviewFiles select[aria-label^="Role"]','feature')
  await phone.click('#reviewFiles button:has-text("Save & next")')
  await phone.waitForSelector('#reviewFiles p:has-text("Saved:")')
  await phone.getByRole('button',{name:'Already organized (1)'}).click()
  await phone.selectOption('#reviewFiles select[aria-label^="Role"]','extra')
  await phone.getByLabel('Extra name').fill('Wrong choice')
  await phone.getByText('Local raw → extras/Wrong choice.mkv').waitFor()
  await phone.getByRole('button',{name:'Save correction'}).click()
  await phone.getByText('Saved: extras/Wrong choice.mkv').waitFor()
  await phone.selectOption('#reviewFiles select[aria-label^="Role"]','trailer')
  await phone.getByRole('button',{name:'Save correction'}).click()
  await phone.getByText('Saved: trailer.mkv').waitFor()
  await phone.selectOption('#reviewFiles select[aria-label^="Role"]','feature')
  await phone.getByRole('button',{name:'Save correction'}).click()
  await phone.locator('#reviewFiles p.live').filter({hasText:'Saved: Example'}).waitFor()
  await phone.click('button:has-text("Back to movie")')
  await phone.getByRole('button',{name:'Compress',exact:true}).click()
  await phone.waitForSelector('#media:has-text("320")')
  await phone.getByText('Track 1 · English · ac3 · 1 ch').waitFor()
  await phone.getByText('Track 3 · Unknown language · ac3 · 6 ch').waitFor()
  assert.equal(await phone.getByRole('checkbox',{name:'Keep track 2'}).count(),0)
  await phone.getByLabel('Hide tracks tagged non-English').uncheck()
  await phone.getByText('Track 2 · French · ac3 · 1 ch').waitFor()
  await phone.getByLabel('Sample position').selectOption('25%')
  const audio=phone.waitForResponse(response=>response.url().includes('/audio/preview?') && response.ok())
  await phone.getByRole('button',{name:'Listen to track 2'}).click()
  const sampleURL=new URL((await audio).url())
  assert.equal(sampleURL.searchParams.get('track'),'1')
  assert.equal(sampleURL.searchParams.get('percent'),'25')
  await phone.waitForFunction(()=>document.querySelector('#samplePlayer').readyState>=2)
  await phone.getByRole('button',{name:'Close sample'}).click()
  await phone.getByRole('checkbox',{name:'Keep track 1'}).check()
  await phone.getByRole('checkbox',{name:'Keep track 3'}).check()
  assert.match(await phone.inputValue('#output'), /^compressed\/movie/)
  const encodedPath=await phone.inputValue('#output')
  const mode=phone.getByLabel('Encoding mode')
  const target=phone.getByLabel('Target video bitrate')
  assert.equal(await mode.inputValue(),'crf')
  assert.equal(await target.isVisible(),false)
  await phone.fill('#crf','21')
  const encodeTag=phone.getByLabel('Version tag (optional)')
  await encodeTag.fill('Grain test')
  await phone.getByText(/Final filename:.* - Grain test\.mp4/).waitFor()
  await phone.click('#preview')
  await phone.locator('#cmd').filter({hasText:' - Grain test.mp4'}).waitFor()
  await encodeTag.fill('')
  await fits(phone)
  await phone.click('#preview')
  await phone.waitForSelector('#cmd:has-text("libx264")')
  assert.match(await phone.innerText('#cmd'),/-crf 21/)
  assert.doesNotMatch(await phone.innerText('#cmd'),/-pass|-b:v/)
  assert.match(await phone.innerText('#cmd'),/-map 0:a:0 .* -map 0:a:2 /)
  assert.doesNotMatch(await phone.innerText('#cmd'),/-map 0:a:1 /)
  await phone.getByLabel('Audio output').selectOption('stereo')
  await phone.getByRole('radio',{name:'Use track 1'}).check()
  await phone.click('#preview')
  await phone.locator('#cmd').filter({hasText:'-ac:a:0 2'}).waitFor()
  assert.doesNotMatch(await phone.innerText('#cmd'),/-c:a:1/)
  await phone.getByLabel('Audio output').selectOption('surround')
  assert.equal(await phone.locator('#preview').isDisabled(),true)
  await phone.getByRole('radio',{name:'Use track 3'}).check()
  await phone.click('#preview')
  await phone.locator('#cmd').filter({hasText:'-c:a:1 aac -ac:a:1 6'}).waitFor()
  await phone.getByLabel('Audio output').selectOption('copy')
  await phone.click('#preview')
  await phone.locator('#cmd').filter({hasText:'-map 0:a:2 -c:a:1 copy'}).waitFor()
  await phone.click('#queue')
  await phone.waitForSelector('#notice:has-text("Queued job")')
  await desktop.waitForSelector('.recent .activity .completed')
  const encodedInfo=await phone.request.get(url+'/probe?input='+encodeURIComponent(encodedPath))
  assert.equal(encodedInfo.ok(),true)
  assert.deepEqual((await encodedInfo.json()).Audio.map(track=>[track.codec_name,track.Channels]),[['aac',2],['ac3',6]])
  await phone.click('button:has-text("Back to movie")')
  const tabs=phone.getByRole('group',{name:'Title file version'})
  await tabs.getByRole('button',{name:'Compressed',exact:true}).click()
  const localBox=phone.getByRole('button',{name:'Local drive · Main feature',exact:true})
  await localBox.click()
  const sheet=phone.getByRole('dialog',{name:'Local drive · Main feature'})
  await sheet.getByText('320 × 180',{exact:true}).waitFor()
  const streamRequest=phone.waitForResponse(response=>response.url().includes('/media/play?') && response.status()===206)
  await sheet.getByRole('button',{name:'Play 12s',exact:true}).click()
  const preview=sheet.locator('video[aria-label="Compressed video preview"]')
  await streamRequest
  await phone.waitForFunction(()=>document.querySelector('video[aria-label="Compressed video preview"]')?.readyState>=2)
  await sheet.getByRole('button',{name:'Close preview',exact:true}).click()
  await preview.waitFor({state:'detached'})
  await sheet.getByText('Compression settings',{exact:true}).waitFor()
  await sheet.getByText('Compression settings',{exact:true}).click()
  await sheet.getByText('Stereo AAC + original · Track 3').waitFor()
  await sheet.getByText('Compression settings',{exact:true}).click()
  await sheet.getByText(encodedPath.split('/').at(-1),{exact:true}).waitFor()
  await sheet.getByRole('button',{name:'Close file information'}).click()
  await tabs.getByRole('button',{name:'Raw',exact:true}).click()
  await localBox.click()
  await sheet.getByText(/Last encode settings/).waitFor()
  await sheet.getByText(/\.mkv$/).first().waitFor()
  await sheet.getByRole('button',{name:/Delete locally: .*\.mkv$/}).click()
  await deletion.getByText(/raw\/movie\/.*\.mkv$/).waitFor()
  await deletion.getByRole('button',{name:'Keep file'}).click()
  await sheet.getByRole('button',{name:'Close file information'}).click()
  await tabs.getByRole('button',{name:'Compressed',exact:true}).click()
  await localBox.click()
  await sheet.getByRole('button',{name:/Delete locally: .*\.mp4$/}).waitFor()
  await sheet.getByText('320 × 180',{exact:true}).waitFor()
  for(const width of [320,390,1366,390]){
    await phone.setViewportSize({width,height:740})
    await fits(phone)
    await sheet.evaluate(el=>Promise.all(el.getAnimations().map(animation=>animation.finished)))
    if(process.env.PANEL_SCREENSHOT && [320,1366].includes(width)) await phone.screenshot({path:`${process.env.PANEL_SCREENSHOT}-${width}.png`})
    const box=await sheet.boundingBox()
    assert.ok(await sheet.locator('.body').evaluate(el=>el.scrollWidth<=el.clientWidth))
    if(width<720) assert.ok(Math.abs(box.y+box.height-740)<2 && box.width===width)
    else assert.ok(box.width<600 && Math.abs(box.x+box.width/2-width/2)<2)
  }
  await phone.getByRole('button',{name:'Close file information'}).click()
  await phone.locator('.movieHero .eyebrow').getByText('Compressed', {exact:true}).waitFor()
  await phone.getByText('Pending scan', {exact:false}).waitFor()
  await phone.route(titleDetailRoute,route=>titleDetail(route,{
    compressed:[[{Name:'Example.mp4',Bytes:50,Revision:'local'},{Name:'Example.mp4',Bytes:40,Revision:'remote'}]],
    compressedFingerprint:'browser-test'
  }))
  await phone.getByRole('button',{name:'Refresh file comparison'}).click()
  await phone.getByRole('button',{name:'Compare copies'}).click()
  const compare=phone.getByRole('dialog',{name:'Local drive · Example'})
  await compare.getByText('Different size',{exact:true}).waitFor()
  await compare.getByRole('button',{name:/Jellyfin · 40 B/}).click()
  await phone.getByRole('dialog',{name:'Jellyfin · Example'}).getByRole('button',{name:'Delete from Jellyfin: Example.mp4'}).waitFor()
  await phone.keyboard.press('Escape')
  const missingFiles=phone.getByRole('button',{name:'Not on Jellyfin',exact:true})
  await missingFiles.click()
  await phone.getByText('No matching local files missing from Jellyfin.').waitFor()
  assert.equal(await phone.locator('.transfer-row').count(),0)
  await missingFiles.click()
  await phone.getByRole('button',{name:'Local drive · Example',exact:true}).click()
  await compare.getByRole('button',{name:'Replace or rename on Jellyfin'}).click()
  const queueFiles = phone.getByRole('button',{name:'Queue upload',exact:true})
  assert.equal(await queueFiles.isDisabled(),true)
  await phone.getByLabel('Replace this remote file').check()
  assert.equal(await queueFiles.isEnabled(),true)
  await phone.getByLabel('Remote filename').fill('Example - 1080p.mp4')
  assert.equal(await queueFiles.isEnabled(),true)
  await fits(phone)
  await phone.unroute(titleDetailRoute)
  await phone.route(titleDetailRoute,route=>titleDetail(route,{
    compressed:[[{Name:'Example.mp4',Bytes:50,Revision:'local'},{Name:'Example - 1080p.mp4',Bytes:50,Revision:'remote'},{Verified:true}]],
    compressedFingerprint:'renamed-copy'
  }))
  await phone.getByRole('button',{name:'Refresh file comparison'}).click()
  await phone.getByText('Verified',{exact:true}).waitFor()
  assert.equal(await phone.getByRole('button',{name:'Download Example - 1080p.mp4'}).count(),0)
  await phone.getByRole('button',{name:'Local drive · Example',exact:true}).click()
  await compare.getByRole('button',{name:'Replace or rename on Jellyfin'}).click()
  assert.equal(await phone.getByLabel('Remote filename').inputValue(),'Example - 1080p.mp4')
  assert.equal(await queueFiles.isDisabled(),true)
  await phone.unroute(titleDetailRoute)
  await phone.getByRole('button',{name:'Refresh file comparison'}).click()
  await localBox.click()
  await phone.click('button:has-text("Recompress")')
  assert.equal(await phone.inputValue('#crf'),'21')
  await phone.getByRole('radio',{name:'Use track 3'}).waitFor()
  assert.equal(await phone.getByLabel('Audio output').inputValue(),'copy')
  assert.equal(await phone.getByRole('radio',{name:'Use track 3'}).isChecked(),true)
  assert.equal(await phone.isChecked('#overwrite'),false)
  await mode.selectOption('two-pass')
  assert.equal(await phone.isVisible('#crf'),false)
  await target.fill('1.25')
  await phone.locator('#bitrateHelp').filter({hasText:'Estimated video size:'}).waitFor()
  for(const width of [320,390,1366,390]){
    await phone.setViewportSize({width,height:740})
    await fits(phone)
  }
  await mode.selectOption('crf')
  assert.equal(await phone.inputValue('#crf'),'21')
  await mode.selectOption('two-pass')
  assert.equal(await target.inputValue(),'1.25')
  await phone.check('#overwrite')
  await phone.click('#preview')
  await phone.locator('#cmd').filter({hasText:'# Pass 2 of 2'}).waitFor()
  const [firstPass,lastPass]=(await phone.innerText('#cmd')).split('# Pass 2 of 2')
  assert.match(firstPass,/-b:v 1250k .* -pass 1 -an -f null -/)
  assert.doesNotMatch(firstPass,/-crf|0:a:|\.mp4/)
  assert.match(lastPass,/-b:v 1250k .* -pass 2 .* -map 0:a:2 -c:a:1 copy/)
  assert.doesNotMatch(lastPass,/-crf/)
  phone.once('dialog',dialog=>dialog.accept())
  const [secondEncode]=await Promise.all([
    phone.waitForResponse(res=>res.url().endsWith('/queue') && res.request().method()==='POST'),
    phone.getByRole('button',{name:'Queue two-pass encode'}).click()
  ])
  const queued=await secondEncode.json()
  assert.deepEqual(queued.taskIDs,[queued.taskID])
  const progress=await phone.request.get(`${url}/progress?taskID=${queued.taskID}`)
  assert.match(await progress.text(),/"Status":"completed"/)
  await phone.click('button:has-text("Back to movie")')
  await tabs.getByRole('button',{name:'Compressed',exact:true}).click()
  await localBox.click()
  await sheet.getByText('Compression settings',{exact:true}).click()
  await sheet.getByText(/Two-pass · 1.25 Mb\/s/).waitFor()
  await sheet.getByRole('button',{name:'Recompress'}).click()
  assert.equal(await mode.inputValue(),'two-pass')
  assert.equal(await target.inputValue(),'1.25')
  assert.equal(await phone.isChecked('#overwrite'),false)
  await phone.click('nav .library')
  await local.locator('.movieCard').filter({hasText:'Example'}).click()
  await tabs.getByRole('button',{name:'Compressed',exact:true}).click()
  await localBox.waitFor()
  const fixtureFolder='Example (2001) [imdbid-tt1234567]'
  await phone.route('**/library/local-only?kind=movie',route=>route.fulfill({json:{[fixtureFolder]:{Raw:0,Compressed:1}}}))
  await phone.route(titleDetailRoute,route=>{
    const raw={Name:`${fixtureFolder}.mkv`,Bytes:50,Revision:'local'}
    return titleDetail(route,{raw:[[raw,{...raw,Revision:'remote'}]],
      compressed:[[{Name:`${fixtureFolder}.mp4`,Bytes:50,Revision:'local'}]],compressedFingerprint:'partial-title'})
  })
  await phone.click('nav .library')
  await libraryTabs.getByRole('button',{name:'Compressed',exact:true}).click()
  await phone.getByRole('button',{name:'Local only',exact:true}).click()
  await local.getByText('1 Compressed local only',{exact:true}).waitFor()
  assert.equal(await remote.count(),0)
  await local.locator('.movieCard').filter({hasText:'Example'}).click()
  await phone.getByRole('button',{name:'Not on Jellyfin',exact:true}).click()
  await phone.getByText('Compressed not on Jellyfin',{exact:true}).waitFor()
  assert.equal(await phone.locator('.transfer-row').count(),1)
  await phone.getByRole('button',{name:'Upload compressed',exact:true}).waitFor()
  await tabs.getByRole('button',{name:'Raw',exact:true}).click()
  await phone.getByText('No matching local files missing from Jellyfin.',{exact:true}).waitFor()
  await phone.getByRole('button',{name:'Not on Jellyfin',exact:true}).click()
  await phone.getByRole('button',{name:'Jellyfin · Main feature',exact:true}).click()
  const remoteRaw=phone.getByRole('dialog',{name:'Jellyfin · Main feature'})
  await remoteRaw.getByText(`${fixtureFolder}.mkv`,{exact:true}).waitFor()
  assert.equal(await remoteRaw.getByRole('group',{name:'File version'}).count(),0)
  await remoteRaw.getByRole('button',{name:/Local drive · 50 B/}).click()
  assert.equal(await tabs.getByRole('button',{name:'Raw'}).getAttribute('aria-pressed'),'true')
  await sheet.getByRole('button',{name:'Close file information'}).click()
  await tabs.getByRole('button',{name:'Compressed'}).click()
  await localBox.click()
  await sheet.getByRole('button',{name:'Upload to Jellyfin'}).click()
  assert.equal(await phone.getByLabel('Remote filename').inputValue(),`${fixtureFolder}.mp4`)
  await phone.getByRole('button',{name:'Cancel',exact:true}).click()
  await fits(phone)
  await phone.getByRole('button',{name:'Back to Library'}).click()
  await local.getByText('1 Compressed local only',{exact:true}).waitFor()
  await phone.getByRole('button',{name:'Local only',exact:true}).click()
  await phone.unroute(titleDetailRoute)
  await phone.unroute('**/library/local-only?kind=movie')

  await phone.click('nav .disc')
  await phone.click('#scanDisc')
  await phone.waitForSelector('#titles input')
  assert.equal(await phone.isVisible('#discNumber'),false)
  await phone.route('**/omdb/search',route=>route.fulfill({json:[{Title:series,Folder:series}]}))
  await phone.selectOption('#library','tv')
  await phone.click('#search')
  await phone.click('#matches button')
  await phone.waitForFunction(()=>document.querySelector('#discNumber').value==='1')
  assert.equal(await phone.inputValue('#destination'),root+'/Disc 01')
  await phone.fill('#discNumber','7')
  assert.equal(await phone.inputValue('#destination'),root+'/Disc 07')
  await fits(phone)
  await phone.selectOption('#library','movie')
  await phone.click('#search')
  await phone.click('#matches button')
  assert.equal(await phone.isVisible('#discNumber'),false)
  assert.equal(await phone.inputValue('#discNumber'),'')
  assert.equal(await phone.inputValue('#destination'),'raw/movie/'+series)
  await phone.click('#unmatch')
  await phone.click('#all')
  await fits(phone)
  await phone.click('#ripOrder .orderRow:nth-child(2) .up')
  await phone.click('nav .queue')
  await phone.click('nav .disc')
  assert.match(await phone.innerText('#ripOrder .orderRow:first-child'),/Title 1/)
  await phone.click('#ripSelected')
  await phone.waitForSelector('#discNotice:has-text("5 individual jobs")')
  await phone.click('.now')
  // Two encodes, discovery and scan precede the five independent title jobs.
  await order(phone,[6,7,8,9])
  await fits(phone)
  await desktop.click('nav .queue')
  await order(desktop,[6,7,8,9])
  const rows = desktop.locator('.waiting')
  await rows.last().dragTo(rows.first())
  await order(desktop,[9,6,7,8])
  await order(phone,[9,6,7,8])
  await phone.click('[aria-label="Move job 9 down"]')
  await order(phone,[6,9,7,8])
  await phone.click('[aria-label="Cancel job 8"]')
  await phone.click('dialog .danger')
  await order(phone,[6,9,7])
  await phone.click('.running .danger')
  await phone.click('dialog .danger')
  await phone.click('.history summary')
  await phone.waitForSelector('.activity .cancelled')
  await phone.click('nav .home')
  await phone.waitForSelector('.running')
  await fits(phone)
  await phone.click('.mobileTop .icon')
  await phone.getByLabel('Jellyfin host').fill('jellyfin.example')
  await phone.getByLabel('TMDb API Read Access Token or API key').fill('test-credential')
  await phone.getByRole('button', {name:'Save settings'}).click()
  await phone.getByText('Settings saved.').waitFor()
  await phone.reload()
  await phone.waitForFunction(() => Array.from(document.querySelectorAll('.preferences input[spellcheck=false]')).some(input => input.value === 'jellyfin.example'))
  await phone.getByText(/TMDb credential configured/).waitFor()
  await fits(phone)
  await phone.click('nav .tools')
  await phone.click('button:has-text("MakeMKV commands")')
  await phone.click('#preview')
  await phone.waitForSelector('#cmd:has-text("makemkvcon")')
  await fits(phone)
  const ejectPage=await browser.newPage({viewport:{width:390,height:844}})
  ejectPage.on('pageerror', e=>errors.push(e.message))
  let ejects=0
  await ejectPage.route('**/config',async route=>{
    const response=await route.fetch()
    return route.fulfill({json:{...await response.json(),live:true,canEjectDisc:true}})
  })
  await ejectPage.route('**/disc/eject',route=>{
    assert.equal(route.request().method(),'POST')
    ejects++
    return ejects===1?route.fulfill({status:409,body:'Wait for queued or active disc jobs to finish before using the tray controls.'}):
      route.fulfill({status:204})
  })
  await ejectPage.route('**/disc/open-tray',route=>{
    assert.equal(route.request().method(),'POST')
    return route.fulfill({status:204})
  })
  await ejectPage.goto(`${url}/#disc`)
  const eject=ejectPage.getByRole('button',{name:'Eject disc',exact:true})
  const open=ejectPage.getByRole('button',{name:'Open empty tray',exact:true})
  await eject.click()
  await ejectPage.getByText('Wait for queued or active disc jobs to finish before using the tray controls.').waitFor()
  await eject.click()
  await ejectPage.getByText('Eject command completed.',{exact:true}).waitFor()
  await open.click()
  await ejectPage.getByText('Tray-open command completed.',{exact:true}).waitFor()
  await ejectPage.locator('#discInput').selectOption('replay')
  assert.equal(await eject.isVisible(),false)
  assert.equal(await open.isVisible(),false)
  await fits(ejectPage)
  await ejectPage.close()
  assert.deepEqual(errors,[])
} finally {
  await browser.close()
}
