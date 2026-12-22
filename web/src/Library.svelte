<script lang="ts">
  import { ArrowLeft } from '@lucide/svelte'
  import Transfer from './Transfer.svelte'
  import TitleArtwork from './TitleArtwork.svelte'
  import type { Job } from './media'

  let {navigate,jobs,initialPath=''}:{
    navigate:(page:string,path?:string)=>void; jobs:Job[]; initialPath?:string
  }=$props()
  const parts=$derived(initialPath.split('/'))
  const side=$derived(parts[0]==='remote'?'remote':'local')
  const tree=$derived(parts[1]==='raw'?'raw':'compressed')
  const kind=$derived(parts[2]==='tv'?'tv':'movie')
  const folder=$derived(parts[3] || '')
  const title=$derived(folder.replace(/\s+\[(?:imdbid-)?tt\d+\]$/i,''))
</script>

<button class="link" onclick={()=>navigate('library')}><ArrowLeft size={16}/>Back to Library</button>
<TitleArtwork {folder} {side} {kind} {jobs}>
  <h2>{title}</h2>
</TitleArtwork>
<Transfer {folder} library={kind} initialTree={tree} {navigate} {jobs}/>
