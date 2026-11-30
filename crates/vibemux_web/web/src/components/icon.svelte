<script lang="ts">
  export type icon_name =
    | 'brand'
    | 'tasks'
    | 'collaborate'
    | 'daemon'
    | 'sessions'
    | 'decisions'
    | 'device'
    | 'refresh'
    | 'sign_out'
    | 'search';

  let {
    name,
    size = 16,
    spinning = false,
  }: { name: icon_name; size?: number; spinning?: boolean } = $props();
</script>

{#if name === 'brand'}
  <svg
    class="vmx_icon vmx_brand_svg"
    width={size}
    height={size}
    viewBox="0 0 64 64"
    fill="none"
    aria-hidden="true"
  >
    <rect width="64" height="64" rx="15.5" fill="#1F1D1B" />
    <path d="M14.5 17.5L32 48L49.5 17.5" stroke="#E28460" stroke-width="8.7" stroke-linecap="round" stroke-linejoin="round" />
    <path d="M24.4 17.5L32 31.6L39.6 17.5" stroke="#FAF9F5" stroke-width="5.3" stroke-linecap="round" stroke-linejoin="round" />
    <circle cx="32" cy="17.5" r="2.4" fill="#F2B87A" />
  </svg>
{:else}
  <svg
    class="vmx_icon"
    class:spinning
    width={size}
    height={size}
    viewBox="0 0 20 20"
    fill="none"
    stroke="currentColor"
    stroke-width="1.6"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
  >
    {#if name === 'tasks'}
      <rect x="3" y="3.5" width="14" height="13" rx="2.5" />
      <path d="M6.5 8h7M6.5 11.8h4.5" />
    {:else if name === 'collaborate'}
      <circle cx="5" cy="10" r="2.1" />
      <circle cx="15" cy="5.5" r="2.1" />
      <circle cx="15" cy="14.5" r="2.1" />
      <path d="M6.9 9.1L13.1 6.4M6.9 10.9L13.1 13.6" />
    {:else if name === 'daemon'}
      <path d="M2.5 10.5h3.2l2-5 2.7 9.5 2.1-5.5 1.3 1h3.7" />
    {:else if name === 'sessions'}
      <rect x="2.5" y="3.5" width="15" height="13" rx="2.5" />
      <path d="M6 8l2.5 2L6 12M10.5 12h3.5" />
    {:else if name === 'decisions'}
      <circle cx="5.5" cy="5.5" r="2" />
      <circle cx="14.5" cy="5.5" r="2" />
      <circle cx="10" cy="14.5" r="2" />
      <path d="M6.8 7.1L9 12.7M13.2 7.1L11 12.7" />
    {:else if name === 'device'}
      <rect x="5.5" y="2.5" width="9" height="15" rx="2" />
      <path d="M9 14.5h2" />
    {:else if name === 'refresh'}
      <path d="M16.2 10a6.2 6.2 0 1 1-1.6-4.2" />
      <path d="M16.4 3.4v3.2h-3.2" />
    {:else if name === 'sign_out'}
      <path d="M8 3.5H5a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h3" />
      <path d="M12.5 6.5L16 10l-3.5 3.5M7.5 10H16" />
    {:else if name === 'search'}
      <circle cx="8.8" cy="8.8" r="5" />
      <path d="M12.6 12.6L16.8 16.8" />
    {/if}
  </svg>
{/if}
