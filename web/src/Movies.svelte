<script lang="ts">
  import { Film, Tv, ChevronRight } from '@lucide/svelte'
  import { overview, bytes, type Job, type LibraryData } from './media'
  let { library, jobs, navigate }:{
    library:LibraryData; jobs:Job[]; navigate:(page:string,path?:string)=>void
  }=$props()
  const matches=$derived(library.Movies.map(movie=>({movie,...overview(movie,jobs,library.Online)})).filter(row=>row.attention)
    .sort((a,b)=>Number(!!b.review)-Number(!!a.review)))
  const shows=$derived(library.Online?Object.entries(library.TVReview ?? {}):[])
  const total=$derived(matches.length+shows.length)
  let expanded=$state(false)
</script>

{#if !library.Online}
  <p class="offline">Media storage is offline. Showing the last known inventory.</p>
{/if}
{#if total}
  <div class="line sectionTitle"><h2>Needs attention <span class="count">{total}</span></h2>
    <button class="link" onclick={()=>navigate('library')}>Library <ChevronRight size={16}/></button>
  </div>
  <div class="movieList">
    {#each shows as [folder,count] (folder)}
      <button class="card movieCard" onclick={()=>navigate('review','raw/tv/'+folder)}>
        <span class="poster"><Tv size={25}/></span>
        <span class="grow"><strong>{folder.split(' [imdbid-')[0]}</strong><small>TV show</small>
          <span class="stage attention">Organize titles · {count} to review</span></span>
        <ChevronRight size={18}/>
      </button>
    {/each}
    {#each matches.filter((row,i)=>expanded || row.review || i+shows.length<4) as row (row.movie.Folder)}
      <button class="card movieCard" onclick={()=>row.review?navigate('review','raw/movie/'+row.movie.Folder):navigate('movie',row.movie.Folder)}>
        {#if row.movie.HasPoster}
          <img class="poster" loading="lazy" src={'/movies/poster?folder='+encodeURIComponent(row.movie.Folder)} alt=""/>
        {:else}
          <span class="poster"><Film size={25}/></span>
        {/if}
        <span class="grow">
          <strong>{row.movie.Title}</strong>
          <small>{row.movie.Year} · {row.files.length} {row.files.length===1?'file':'files'} · {bytes(row.size)}</small>
          <span class={['stage',{attention:row.attention}]}>{row.review?`Organize titles · ${row.review} to review`:row.status}</span>
          {#if row.running}<progress max="100" value={row.running.Percent} aria-label="Movie progress"></progress>{/if}
        </span>
        <ChevronRight size={18}/>
      </button>
    {/each}
  </div>
  {#if total>4 && matches.some(row=>!row.review)}
    <button class="link" onclick={()=>expanded=!expanded}>{expanded?'Show fewer':'Show all'}</button>
  {/if}
{/if}
