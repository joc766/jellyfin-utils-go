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
export type Preview = {Fingerprint:string;Files:FileEntry[];Existing:FileEntry[];LocalError?:string;RemoteError?:string;Renamed?:CopyCheck[];Encoded?:Record<string,string>;RawSources?:Record<string,string>}
export type Inventory = {tree:Tree;localFolder:string;remoteFolder:string;localRoot:string;remoteRoot:string;plan?:Preview;error?:string}
export type FileVersion = {name:string;inventory:Inventory;local?:FileEntry;remote?:FileEntry;check?:CopyCheck}
export type TitleFile = {id:string;name:string;raw?:FileVersion;compressed?:FileVersion;record?:MovieFile;
  source?:'recorded'|'assumed'|'selected'|'none';choice?:string;
  rawSource?:FileVersion}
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

const stem=(name:string)=>name.replace(/\.[^/.]+$/,'').toLowerCase()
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
export function descriptors(kind:string,name:string,local?:Entry,remote?:Entry) {
  return trees.map(tree=>{
    const localFolder=(tree==='raw'?local?.RawFolder:local?.CompressedFolder) || name
    const remoteFolder=(tree==='raw'?remote?.RawFolder:remote?.CompressedFolder) || name
    return {tree,localFolder,remoteFolder,localRoot:`${tree}/${kind}/${localFolder}`,remoteRoot:`${tree}/${kind}/${remoteFolder}`}
  })
}
function fileVersions(inventory:Inventory):FileVersion[] {
  const remote=new Map(inventory.plan?.Existing.map(file=>[file.Name,file]))
  const byLocal=new Map<string,CopyCheck[]>()
  for(const check of inventory.plan?.Renamed ?? []) {
    const candidates=byLocal.get(check.LocalName) ?? []
    candidates.push(check)
    byLocal.set(check.LocalName,candidates)
  }
  const versions:FileVersion[]=[]
  // Give an exact local name first claim to its remote counterpart.
  const local=(inventory.plan?.Files ?? []).filter(file=>!file.CachedPoster && !file.CachedBackdrop)
  const exactNames=new Set(local.map(file=>file.Name))
  for(const file of local) {
    const candidates=byLocal.get(file.Name)
    const check=remote.has(file.Name)?candidates?.find(candidate=>candidate.RemoteName===file.Name):
      candidates?.find(candidate=>candidate.Verified && remote.has(candidate.RemoteName) && !exactNames.has(candidate.RemoteName))
    const other=remote.get(check?.RemoteName ?? file.Name)
    if(other) remote.delete(other.Name)
    versions.push({name:file.Name,inventory,local:file,remote:other,check})
  }
  for(const file of remote.values()) versions.push({name:file.Name,inventory,remote:file})
  return versions
}

export function missingVideo(v:FileVersion) {
  return !!v.local && !v.local.ReadOnly && video(v.name) && !v.remote && !!v.inventory.plan &&
    !v.inventory.plan.RemoteError && !v.inventory.plan.LocalError
}

export function titleFiles(inventories:Inventory[],records:MovieFile[],jobs:Job[]):TitleFile[] {
  const versions=inventories.flatMap(fileVersions)
  const raw=versions.filter(v=>v.inventory.tree==='raw')
  const compressed=versions.filter(v=>v.inventory.tree==='compressed')
  const rawByPath=new Map(raw.map(v=>[versionPath(v),v]))
  // Key links by encode, so multiple outputs can point to the same source.
  const recorded=new Map<string,string>()
  for(const job of jobs) {
    const m=job.Media
    if(job.Status==='completed' && m?.Options && !recorded.has(m.Output)) recorded.set(m.Output,m.Input)
  }
  for(const record of records) if(record.Output && record.Options && record.EncodedTo===record.OutputRevision) {
    recorded.set(record.Output,record.Raw)
  }
  for(const inventory of inventories) {
    for(const [input,output] of Object.entries(inventory.plan?.Encoded ?? {})) recorded.set(output,input)
  }
  const byRaw=new Map(records.map(file=>[file.Raw,file]))
  const byOutput=new Map(records.filter(file=>file.Output).map(file=>[file.Output,file]))
  function identity(v:FileVersion) {
    const tag=tagOf(v)
    return tag?.Role==='episode' || tag?.Role==='feature'?`${tag.Role}/${tag.Label}`:''
  }
  function unique(key:(v:FileVersion)=>string) {
    const result=new Map<string,FileVersion|undefined>()
    for(const v of raw) {
      const value=key(v)
      if(value && video(v.name) && !numberedRip.test(versionPath(v)) && !v.local?.ReadOnly) {
        result.set(value,result.has(value)?undefined:v)
      }
    }
    return result
  }
  const byStem=unique(v=>stem(v.name))
  const byRole=unique(identity)
  const result:TitleFile[]=compressed.map(version=>{
    const output=versionPath(version)
    const known=recorded.get(output)
    const choice=version.inventory.plan?.RawSources?.[output]
    const match=known ? rawByPath.get(known) : choice!==undefined ? rawByPath.get(choice) :
      video(version.name) ? byStem.get(stem(version.name)) ?? byRole.get(identity(version)) : undefined
    const source=known?'recorded':choice!==undefined?'selected':match?'assumed':'none'
    return {id:`compressed/${version.name}`,name:version.name,rawSource:match,compressed:version,
      record:byOutput.get(output),source,choice}
  })
  for(const version of raw) {
    result.push({id:`raw/${version.name}`,name:version.name,raw:version,record:byRaw.get(versionPath(version))})
  }
  return result.sort((a,b)=>filenameOrder.compare(fileLabel(a),fileLabel(b)) || filenameOrder.compare(a.name,b.name))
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
