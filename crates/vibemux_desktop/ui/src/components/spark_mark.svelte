<script lang="ts">
  interface Props {
    size?: number;
    spin?: boolean;
  }
  let { size = 30, spin = false }: Props = $props();
</script>

<span class="spark_mark" class:spinning={spin} aria-hidden="true">
  <svg width={size} height={size} viewBox="0 0 64 64" fill="none">
    <rect width="64" height="64" rx="15.5" fill="#1F1D1B" />
    <path
      d="M14.5 17.5L32 48L49.5 17.5"
      stroke="#E28460"
      stroke-width="8.7"
      stroke-linecap="round"
      stroke-linejoin="round"
    />
    <path
      d="M24.4 17.5L32 31.6L39.6 17.5"
      stroke="#FAF9F5"
      stroke-width="5.3"
      stroke-linecap="round"
      stroke-linejoin="round"
    />
    <circle cx="32" cy="17.5" r="2.4" fill="#F2B87A" />
  </svg>
</span>

<style>
  .spark_mark {
    display: inline-grid;
    place-items: center;
    border-radius: 8px;
    overflow: hidden;
    flex-shrink: 0;
  }
  .spark_mark.spinning {
    animation: vibe_spin 1.8s linear infinite;
  }
  @media (prefers-reduced-motion: reduce) {
    .spark_mark.spinning {
      animation: none;
    }
  }
  :global([data-reduce-motion='true']) .spark_mark.spinning {
    animation: none;
  }
  @keyframes vibe_spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
