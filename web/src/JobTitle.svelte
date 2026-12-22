<script lang="ts">
  import { jobLink, describe, type Job } from './media'
  let {job}:{job:Job}=$props()
  const href=$derived(jobLink(job))
  const title=$derived(describe(job).title)
</script>

{#if href}<a {href}>{title}</a>{:else}{title}{/if}

<style>
  a {color:inherit;text-decoration:none}
  a:hover,a:focus-visible {text-decoration:underline}
</style>
