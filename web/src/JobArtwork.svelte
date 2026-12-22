<script lang="ts">
  import { Download, Upload } from '@lucide/svelte'
  import type { Job } from './media'
  let {job}:{job:Job}=$props()
  let unavailable=$state('')
  const folder=$derived(job.Media?.Folder || job.Media?.BrowsePath?.split('/')[2] || '')
  const imdb=$derived(folder.match(/\[(?:imdbid-)?(tt[0-9]{5,12})\]$/i)?.[1].toLowerCase())
  const poster=$derived(imdb ? '/library/poster?imdb='+encodeURIComponent(imdb) : '/movies/poster?folder='+encodeURIComponent(folder))
</script>

{#if folder && unavailable!==folder}
  <img src={poster} alt="" onerror={()=>unavailable=folder}/>
{:else}
  <span class="tile">{#if job.Media?.Kind==='download'}<Download size={20}/>{:else}<Upload size={20}/>{/if}</span>
{/if}

<style>
  img {width:42px;aspect-ratio:2/3;object-fit:cover;border-radius:6px;flex:none}
</style>
