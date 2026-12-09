<script lang="ts"></script>

<header>
  <div>
    <h1>Listeners</h1>
    <p class="muted">
      Each listener accepts app connections on a local port and forwards them to one upstream
      database. Closing this window keeps QueryTap running in the tray.
    </p>
  </div>
</header>
<section class="empty panel">
  <h2>No listeners yet</h2>
  <p class="muted">Listeners arrive in the next build.</p>
</section>

<style>
  header {
    padding: 16px 24px;
    border-bottom: 1px solid var(--rule);
  }

  p {
    margin: 4px 0 0;
  }

  .empty {
    margin: 24px;
    padding: 32px;
    text-align: center;
  }
</style>
