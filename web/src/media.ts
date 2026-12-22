export type Config = { host: string; root: string; live: boolean; canEjectDisc: boolean; omdbConfigured: boolean; presets: string[]; tunes: string[] }
export type StorageInfo = { total: number; available: number }
export type Job = {
  Media?: { Folder: string; Input:string; Output:string; Source:string; Kind?:string; BrowsePath?:string; Options?: EncodeOptions; BatchID?:string; BatchName?:string; ScanID?:number; RipDuration?:string }
  QueuedAt?: number; EndedAt?: number
  ID: number; Label: string; Status: string; Finished: boolean; ErrMsg: string
  Percent: number; ElapsedSeconds: number; RemainingSeconds?: number
  Duration: number; OutTimeSeconds: number; Speed: string; TotalSize: number
  EncodePass?: number
  TransferBytesPerSecond?: number; TransferTotalBytes?: number
  TransferPhase?: string
  CanPause?: boolean; CleaningUp?: boolean
  MakeMKV?: {
    TotalName: string; CurrentName: string; Current: number; Max: number
    Disc: string; DiscType: string; Drives?: Record<string,string>
    Titles?: Record<string,{Name:string; Duration:string}>
  }
}

export type EncodeOptions = {
  Source:string; Height:number; CRF:number|null; Preset:string; Tune:string; Deinterlace:string
  RateControl?:'crf'|'two-pass'; VideoKbps?:number
  Parity:string; Audio:string; Track:number; Tracks?:number[]; DetectCrop:boolean; Level41:boolean
}
export type MovieFile = {
  Raw:string; Output:string; Origin:string; Source:string; Role:string
  RawRevision:string; OutputRevision:string; EncodedFrom:string; EncodedTo:string
  RawBytes:number; OutputBytes:number; Options?:EncodeOptions
}
type DiscRecord = {Label:string; Source:string; Titles:Record<string,{Name:string; Duration:string; Size:string}>}
export type Movie = {
  Folder:string; Title:string; Year:string; IMDb:string; Director:string; Genre:string; Runtime:string
  HasPoster:boolean; Metadata:boolean; Files:Record<string,MovieFile>; Discarded:Record<string,boolean>
  Discs:Record<string,DiscRecord>
  PendingScan?:DiscRecord; PendingDisc:string
}
export type LibraryData = {Online:boolean; Movies:Movie[]; TVReview?:Record<string,number>}
export type LatestDisc = {Dir:string; Label:string; ScanID:number; Jobs:Job[]}
export type RawTitle = {Path:string;Revision:string;Origin:string;Duration:string;Output:string;ScanID:number;Pending:boolean;Bytes:number}

export function sourceName(source:string) {
  return source==='bd'?'Blu-ray':source==='dvd'?'DVD':''
}

export function encodingLabel(options:EncodeOptions) {
  if(options.RateControl==='two-pass' && options.VideoKbps) {
    const kbps=options.VideoKbps
    return `Two-pass · ${kbps>=1000?`${kbps/1000} Mb/s`:`${kbps} kb/s`}`
  }
  return `CRF ${options.CRF ?? (options.Source==='dvd'?20:18)}`
}

export function titleJobs(jobs:Job[], kind:string, ...folders:(string|undefined)[]) {
  const imdb=(folder:string)=>folder.match(/\[(?:imdbid-)?(tt\d+)\]$/i)?.[1].toLowerCase()
  function matches(name:string) {
    return folders.some(folder=>folder && (folder===name || (imdb(name) && imdb(name)===imdb(folder))))
  }
  return jobs.filter(({Media})=>{
    if(!Media) return false
    if(kind==='movie' && Media.Folder && matches(Media.Folder)) return true
    return [Media.BrowsePath,Media.Input,Media.Output].some(value=>{
      const parts=value?.split('/') ?? []
      const index=parts.findIndex((part,i)=>(part==='raw' || part==='compressed') && parts[i+1]===kind)
      return index>=0 && !!parts[index+2] && matches(parts[index+2])
    })
  })
}

export function titleJobStatus(job:Job) {
  if(job.Status==='queued') return job.Media?.Kind==='vmaf'?'VMAF queued':'Queued'
  if(job.Status==='paused') return 'Paused'
  if(job.EncodePass) return `Pass ${job.EncodePass} of 2 · ${Math.floor(job.Percent)}%`
  if(job.TransferPhase==='verifying') return 'Verifying'
  if(job.TransferPhase==='publishing') return 'Finishing'
  const action=job.Media?.Kind==='download'?'Downloading':job.Media?.Kind==='transfer'?'Uploading':
    job.Media?.Kind==='vmaf'?'Testing VMAF':job.Media?.Input?'Compressing':'Ripping'
  return job.Percent>=10 ? `${action} · about ${Math.min(100,Math.round(job.Percent/10)*10)}%` : action
}

export function folderTransferGroups(jobs:Job[]) {
  const groups=new Map<string,Job[]>()
  for(const job of jobs) {
    const id=job.Media?.BatchID
    if(!id) continue
    if(!groups.has(id)) groups.set(id,[])
    groups.get(id)!.push(job)
  }
  return [...groups.entries()].filter(([,files])=>files.some(job=>!job.Finished))
    .map(([id,files])=>({id,name:files[0].Media?.BatchName || 'Folder upload',files:files.sort((a,b)=>a.ID-b.ID)}))
}

export function fileStatus(f: MovieFile) {
  if (!f.RawRevision && !f.OutputRevision) return 'Missing'
  if (f.EncodedTo && f.OutputRevision && f.EncodedTo!==f.OutputRevision) return 'Output changed'
  if (f.EncodedFrom && f.RawRevision && f.EncodedFrom!==f.RawRevision && f.OutputRevision) return 'Source changed'
  if (!f.RawRevision) return 'Compressed only'
  if (f.Role==='Unreviewed') return 'Review'
  if (!f.OutputRevision) return 'Compress'
  return 'Compressed'
}

export function overview(movie:Movie, jobs:Job[], online:boolean) {
  const files = Object.values(movie.Files)
  const related = jobs.filter(j=>j.Media?.Folder===movie.Folder)
  const running = related.find(j=>!j.Finished && j.Status!=='paused' && !j.CleaningUp)
  const paused = related.some(j=>j.Status==='paused')
  const issue = related.find(j=>j.Finished)
  const review = files.filter(f=>f.Role==='Unreviewed' && f.RawRevision && f.RawBytes>0).length
  const encode = files.filter(f=>fileStatus(f)==='Compress').length
  const changed = files.some(f=>fileStatus(f).endsWith('changed') || fileStatus(f)==='Missing')
  const readyToRip = !files.length && !!movie.PendingScan
  const status = !online ? 'Storage offline' :
    running?.Media?.Kind==='vmaf' || running?.EncodePass ? titleJobStatus(running) :
    running ? running.Status==='queued'?'Queued':running.Media?.Kind==='download'?'Downloading':running.Media?.Kind==='transfer'?'Transferring':running.Media?.Input?'Compressing':'Ripping' :
    paused ? 'Transfer paused' :
    issue?.Status==='failed' || issue?.Status==='interrupted' ? 'Check job' :
    review ? `${review} to review` : changed ? 'Check files' : encode ? 'Compress' :
    files.length ? 'Compressed' : readyToRip ? 'Ready to rip' : 'No local video'
  return {
    status, review, encode, running, files, related,
    size:files.reduce((sum,f)=>sum+f.RawBytes+f.OutputBytes,0),
    attention:online && (!!review || changed || status==='Check job' || (!running && (encode>0 || status==='Ready to rip')))
  }
}

export async function request<T>(url: string, method = 'GET', body?: unknown, signal?: AbortSignal): Promise<T> {
  const response = await fetch(url, {
    method, body: JSON.stringify(body),
    headers: body ? {'Content-Type':'application/json'} : {},
    signal: signal ?? (method === 'GET' ? AbortSignal.timeout(20000) : undefined)
  })
  if (!response.ok) {
    if(response.headers.get('Content-Type')?.includes('application/json')) {
      const result=await response.json()
      throw Error(result.error?.message || response.statusText)
    }
    throw Error((await response.text()).trim() || response.statusText)
  }
  return response.status === 204 ? undefined as T : response.json()
}

export function clockTime(seconds: number) {
  const n = Math.floor(seconds)
  return [Math.floor(n/3600), Math.floor(n/60)%60, n%60].map(v => String(v).padStart(2,'0')).join(':')
}

export function bytes(n: number) {
  const unit = Math.min(4, Math.floor(Math.log10(Math.max(1,n))/3))
  return `${Number((n/1000**unit).toFixed(1))} ${['B','KB','MB','GB','TB'][unit]}`
}

export function describe(job: Job) {
  const parts = job.Label.split(' · ')
  const replay = parts[0] === 'Replay'
  if (replay) parts.shift()
  const encode = parts[0] === 'Encode'
  if (job.Media?.Kind==='vmaf') return {
    title:job.Media.Output.split('/')[2].split(' [imdbid-')[0],
    action:`VMAF · ${parts[1]} · ${job.Media.Output.split('/').at(-1)}`, encode:false
  }
  const download = job.Media?.Kind === 'download'
  const transfer = job.Media?.Kind === 'transfer' || download
  if (transfer) return {
    title:parts[1]?.split(' [imdbid-')[0] || job.Media!.Folder,
    action:[download?'Download from Jellyfin':'Send to Jellyfin',parts[2]].filter(Boolean).join(' · '), encode:false, transfer:true
  }
  const rip = parts[0] === 'MakeMKV' && parts[1] === 'rip'
  const path = encode || rip ? parts.at(-1)! : ''
  const names = path.split('/')
  const movie = names.find(n => /\[imdbid-tt\d+\]/.test(n))
  const title = movie?.split(' [imdbid-')[0] || names.at(-1)?.replace(/\.(mp4|mkv)$/i, '') ||
    job.MakeMKV?.Disc || (parts[1] === 'drives' ? 'Find disc drives' : 'Scan disc')
  const options=job.Media?.Options
  const action = encode ? options?encodingLabel(options):'Compress' : rip ? 'Rip' : 'MakeMKV'
  const pass=job.EncodePass && !job.Finished ? `Pass ${job.EncodePass} of 2`:''
  const detail = encode && movie ? names.at(-1) : parts.find(p => p.startsWith('title ')) || parts.find(p => p.startsWith('disc:'))
  return { title, action: [replay && 'Simulation', pass, action, detail].filter(Boolean).join(' · '), encode }
}

export function jobLink(job:Job) {
  const media = job.Media
  if (media?.Kind === 'download' && media.BrowsePath) return '#files/'+encodeURIComponent('remote/'+media.BrowsePath)
  if (media?.Folder) return '#movie/'+encodeURIComponent(media.Folder)
  if (media?.BrowsePath) return '#files/'+encodeURIComponent('local/'+media.BrowsePath)
}
