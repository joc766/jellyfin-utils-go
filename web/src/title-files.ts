import type { Job, MovieFile } from './media'

export type Tree = 'raw' | 'compressed'
export const trees:Tree[] = ['raw','compressed']
export const versionName:Record<Tree,string> = {raw:'Raw',compressed:'Compressed'}
export const basename=(name:string)=>name.slice(name.lastIndexOf('/')+1)
export const dirname=(name:string)=>name.slice(0,Math.max(0,name.lastIndexOf('/')))
export const filenameOrder=new Intl.Collator(undefined,{numeric:true,sensitivity:'base'})
export const video=(name:string)=>/\.(mkv|mp4|mov|m2ts|vob|ts|avi|mpeg|mpg)$/i.test(name)
export const artwork=(name:string)=>/(?:^(poster|cover|folder|thumb|thumbnail|landscape|backdrop|fanart)|-(?:poster|thumb))\.(jpe?g|png|webp)$/i.test(basename(name))

type MediaTag = {Role:string;Label:string;Version?:string;Height?:number;Season?:number;Episode?:number}
export type QualityScore = {
  Score:number; Full:boolean; Start:number; Duration:number; Tested:number; Frames:number
  Width:number; Height:number; Rate:string; Model:string; Raw:string; Output:string
}
export const scoreLabel=(test:QualityScore)=>`VMAF ${test.Score.toFixed(2)} · ${test.Full?'Full':'Sample'}`
export type FileEntry = {Name:string;Bytes:number;Revision:string;Tag?:MediaTag;VMAF?:QualityScore[];CachedPoster?:boolean;CachedBackdrop?:boolean;Modified?:number;ReadOnly?:boolean}
type CopyCheck = {LocalName:string;RemoteName:string;Verified:boolean;Checking:boolean}
type Preview = {Fingerprint:string;Files:FileEntry[];Existing:FileEntry[];LocalError?:string;RemoteError?:string}
export type Inventory = {tree:Tree;localFolder:string;remoteFolder:string;localRoot:string;remoteRoot:string;plan?:Preview}
export type FileVersion = {name:string;inventory:Inventory;local?:FileEntry;remote?:FileEntry;check?:CopyCheck}
export type TitleFile = {id:string;name:string;raw?:FileVersion;compressed?:FileVersion;record?:MovieFile;
  source?:'recorded'|'assumed'|'selected'|'none';choice?:string;
  rawSource?:FileVersion}
export type TitleDetail = {
  kind:string;folder:string
  inventories:{tree:Tree;localFolder:string;remoteFolder:string;localPresent:boolean;remotePresent:boolean;
    fingerprint?:string;localError?:string;remoteError?:string;checkingCopies?:boolean}[]
  files:{id:string;tree:Tree;name:string;local?:FileEntry & {path:string};remote?:FileEntry & {path:string};check?:CopyCheck;
    source?:{kind:NonNullable<TitleFile['source']>;fileId?:string;choice?:string}}[]
}

// Render the pairs and source links resolved by the server.
export function titleFileView(detail:TitleDetail, records:MovieFile[]) {
  const inventories=detail.inventories.map((entry):Inventory=>({
    ...entry,
    localRoot:`${entry.tree}/${detail.kind}/${entry.localFolder}`,
    remoteRoot:`${entry.tree}/${detail.kind}/${entry.remoteFolder}`,
    plan:{Fingerprint:entry.fingerprint ?? '',LocalError:entry.localError,RemoteError:entry.remoteError,Files:[],Existing:[]}
  }))
  const byTree=new Map(inventories.map(inventory=>[inventory.tree,inventory]))
  const versions=new Map<string,FileVersion>()
  for(const file of detail.files) {
    const inventory=byTree.get(file.tree)
    if(!inventory?.plan) continue
    if(file.local) inventory.plan.Files.push(file.local)
    if(file.remote) inventory.plan.Existing.push(file.remote)
    versions.set(file.id,{...file,inventory})
  }
  const byPath=new Map(records.flatMap(file=>[[file.Raw,file],[file.Output,file]] as const))
  const rows=detail.files.flatMap((file):TitleFile[]=>{
    const version=versions.get(file.id)
    if(!version) return []
    return [{id:file.id,name:file.name,[file.tree]:version,record:byPath.get(versionPath(version)),
      rawSource:versions.get(file.source?.fileId ?? ''),source:file.source?.kind,choice:file.source?.choice}]
  })
  return {inventories,files:rows.sort((a,b)=>filenameOrder.compare(fileLabel(a),fileLabel(b)) || filenameOrder.compare(a.name,b.name))}
}
export const versionPath=(v:FileVersion)=>`${v.inventory.localRoot}/${v.name}`

const tagOf=(v?:FileVersion)=>v?.local?.Tag ?? v?.remote?.Tag
export function fileRoleLabel(row:TitleFile) {
  const ownTag=tagOf(row.compressed ?? row.raw)
  const source=tagOf(row.rawSource)
  const tag=(!ownTag || ownTag.Role==='video') && source?.Role==='episode'?source:ownTag
  if(tag) return tag.Label
  if(row.record?.Role==='Main feature') return 'Main feature'
  return video(row.name)?basename(row.name).replace(/\.[^.]+$/,''):basename(row.name)
}
export function fileLabel(row:TitleFile) {
  const version=tagOf(row.compressed)?.Version || tagOf(row.raw)?.Version
  return [fileRoleLabel(row),version].filter(Boolean).join(' · ')
}

const numberedRip=/^raw\/(?:movie|tv)\/[^/]+ \([^/]+\) \[imdbid-tt\d+\](?:\/Disc \d+)?\/Title \d+\.mkv$/
export const isLocalSource=(v:FileVersion)=>!!v.local && !v.local.ReadOnly && video(v.name) && !numberedRip.test(versionPath(v))
export const matchedFolder=(name:string)=>/^[^./][^/]* \([^/()]+\) \[imdbid-tt\d{5,12}\]$/.test(name)
export function reviewable(v:FileVersion) {
  if(!v.local || v.local.ReadOnly || !matchedFolder(v.inventory.localFolder)) return false
  return numberedRip.test(`${v.inventory.localRoot}/${v.name}`) ||
    /^(?:extras\/)?[^./][^/]*\.mkv$/.test(v.name) ||
    (v.inventory.localRoot.startsWith('raw/tv/') && /^Season \d+\/[^./][^/]*\.mkv$/.test(v.name))
}

export type Entry = {Folder:string;RawFolder?:string;CompressedFolder?:string}
export function findTitle(titles:Entry[], name:string) {
  const exact=titles.find(title=>[title.Folder,title.RawFolder,title.CompressedFolder].includes(name))
  if(exact) return exact
  const imdb=(name:string)=>name.match(/\[(?:imdbid-)?(tt\d+)\]$/i)?.[1].toLowerCase()
  const id=imdb(name)
  const candidates=id?titles.filter(title=>imdb(title.Folder)===id):[]
  return candidates.length===1?candidates[0]:undefined
}
export function missingVideo(v:FileVersion) {
  return !!v.local && !v.local.ReadOnly && video(v.name) && !v.remote && !!v.inventory.plan &&
    !v.inventory.plan.RemoteError && !v.inventory.plan.LocalError
}

export function matchesFileJob(job:Job, version:FileVersion) {
  const m=job.Media
  if(!m) return false
  const local=`${version.inventory.localRoot}/${version.name}`
  const remote=`${version.inventory.remoteRoot}/${version.remote?.Name ?? version.name}`
  if(m.Kind==='download') return m.Output===local || m.Input.endsWith('/'+remote)
  if(m.Kind==='transfer') return m.Output.endsWith('/'+remote) || (m.Input===version.name &&
    (m.BrowsePath===version.inventory.localRoot || !!m.BrowsePath?.startsWith(version.inventory.localRoot+'/')))
  return m.Input===local || m.Output===local
}

export function nextFileAction(row:TitleFile) {
  const {raw,compressed}=row
  const preferred=compressed ?? raw!
  if(raw?.local && !raw.local.ReadOnly && video(raw.name)) {
    if(row.record?.Role==='Unreviewed' || numberedRip.test(`${raw.inventory.localRoot}/${raw.name}`)) return 'review'
    if(!compressed && !raw.inventory.plan?.LocalError) return 'compress'
  }
  if(!preferred.local && preferred.remote && (video(preferred.name) || artwork(preferred.name))) return 'download'
  if(!preferred.local || preferred.inventory.plan?.RemoteError) return
  if(preferred.check?.Verified) return 'verified'
  if(preferred.check?.Checking) return 'checking'
  if(preferred.remote) return 'compare'
  if(!preferred.local.ReadOnly) return 'upload'
}
