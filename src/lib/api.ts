import { askAiApi } from './api/askai';
import { auditApi } from './api/audit';
import { autoExplainApi } from './api/autoexplain';
import { planHistoryApi } from './api/planhistory';
import { caApi } from './api/ca';
import { explainApi } from './api/explain';
import { indexesApi } from './api/indexes';
import { exportApi } from './api/export';
import { listenersApi } from './api/listeners';
import { maskingApi } from './api/masking';
import { queriesApi } from './api/queries';
import { replayApi } from './api/replay';
import { rulesApi } from './api/rules';
import { statsApi } from './api/stats';
import { timelineApi } from './api/timeline';
import { storageApi } from './api/storage';
import { serversApi } from './api/servers';
import { tokensApi } from './api/tokens';
import { tuningApi } from './api/tuning';
export * from './api/askai';
export * from './api/audit';
export * from './api/autoexplain';
export * from './api/ca';
export * from './api/explain';
export * from './api/indexes';
export * from './api/export';
export * from './api/listeners';
export * from './api/masking';
export * from './api/planhistory';
export * from './api/queries';
export * from './api/replay';
export * from './api/rules';
export * from './api/stats';
export * from './api/timeline';
export * from './api/storage';
export * from './api/servers';
export * from './api/transport.svelte';
export * from './api/tokens';
export * from './api/tuning';

// One file per feature in ./api. Add a feature's types and calls there, then list it here.

export const api = {
  ...askAiApi,
  ...auditApi,
  ...storageApi,
  ...listenersApi,
  ...queriesApi,
  ...rulesApi,
  ...caApi,
  ...tuningApi,
  ...serversApi,
  ...maskingApi,
  ...exportApi,
  ...explainApi,
  ...statsApi,
  ...timelineApi,
  ...autoExplainApi,
  ...planHistoryApi,
  ...indexesApi,
  ...replayApi,
  ...tokensApi,
};
