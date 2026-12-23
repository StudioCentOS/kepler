import type { AgentSkill, MemoryEntry, MemoryType } from './commandCenter';

export type StoreCategory = 'skills' | 'mcp' | 'plugins' | 'themes' | 'policies' | 'capabilities';

export interface CuratedMcpCatalogItem {
  slug: string;
  name: string;
  description: string;
  transport: 'http' | 'stdio';
  defaultEndpointUrl?: string;
  defaultCommand?: string;
  category: 'code' | 'data' | 'browser' | 'ops' | 'docs' | 'memory';
  tools: string[];
  secretEnvVar?: string;
  mcpAppSpec?: 'SEP-1865';
}

export interface InstalledMcpServer {
  id: string;
  slug: string;
  name: string;
  description: string;
  transport: 'http' | 'stdio';
  endpointUrl?: string;
  command?: string;
  category: 'code' | 'data' | 'browser' | 'ops' | 'docs' | 'memory';
  tools: string[];
  enabled: boolean;
  status: 'installed' | 'connected' | 'error';
  source: 'curated' | 'registry' | 'custom';
  secretEnvVar?: string;
  hasSecret?: boolean;
  mcpAppSpec?: 'SEP-1865';
  lastTestedAt?: string;
  lastError?: string;
  installedAt: string;
  updatedAt: string;
}

export type PluginCategory =
  | 'language'
  | 'lint'
  | 'testing'
  | 'git'
  | 'security'
  | 'database'
  | 'api'
  | 'devops'
  | 'orchestration'
  | 'cloud'
  | 'design'
  | 'ai'
  | 'docs';

export type PluginEcosystem =
  | 'kepler'
  | 'antigravity'
  | 'anthropic'
  | 'openai'
  | 'google_cloud'
  | 'mcp_market'
  | 'cloud'
  | 'design'
  | 'devtools';

export type OfficialMarketSource =
  | 'kepler'
  | 'all'
  | 'antigravity'
  | 'mcp_market'
  | 'anthropic'
  | 'openai'
  | 'google'
  | 'skills_market'
  | 'open_vsx';

export interface CuratedPluginCatalogItem {
  slug: string;
  name: string;
  publisher: string;
  version: string;
  description: string;
  category: PluginCategory;
  ecosystem?: PluginEcosystem;
  builtIn?: boolean;
  setupRequired?: boolean;
  defaultDisabled?: boolean;
  companionMcpSlug?: string;
  secretEnvVar?: string;
  setupHint?: string;
  docsUrl?: string;
  /** What is missing, when nothing is behind the plugin. The server says it. */
  notConnected?: string;
  capabilities: string[];
}

export interface InstalledPlugin {
  id: string;
  slug: string;
  name: string;
  publisher: string;
  version: string;
  description: string;
  category: PluginCategory;
  ecosystem?: PluginEcosystem;
  builtIn?: boolean;
  setupRequired?: boolean;
  companionMcpSlug?: string;
  secretEnvVar?: string;
  setupHint?: string;
  docsUrl?: string;
  endpointUrl?: string;
  configured?: boolean;
  hasSecret?: boolean;
  capabilities: string[];
  /** Present when the plugin gives nothing to the agents: what is missing. */
  notConnected?: string;
  enabled: boolean;
  source: 'curated' | 'open_vsx' | 'custom' | 'antigravity' | 'anthropic' | 'openai' | 'google' | 'mcp_market';
  installedAt: string;
  updatedAt: string;
}

export interface OfficialSkillCatalogItem {
  slug: string;
  name: string;
  publisher: string;
  source: 'antigravity' | 'anthropic' | 'openai' | 'google' | 'mcp_market';
  description: string;
  tags: string[];
  rawUrl?: string;
  docsUrl?: string;
  markdownBody: string;
}

export interface LiveMarketplaceItem {
  id: string;
  kind: 'plugin' | 'mcp' | 'skill';
  slug: string;
  name: string;
  publisher: string;
  version: string;
  description: string;
  source: Exclude<OfficialMarketSource, 'all'>;
  category: string;
  liveFromRegistry: boolean;
  builtIn?: boolean;
  setupRequired?: boolean;
  secretEnvVar?: string;
  companionMcpSlug?: string;
  transport?: 'http' | 'stdio';
  command?: string;
  endpointUrl?: string;
  tools?: string[];
  capabilities?: string[];
  tags?: string[];
  rawSkillUrl?: string;
  markdownBody?: string;
  docsUrl?: string;
  mcpAppSpec?: 'SEP-1865';
  /** Present when nothing is behind the card: what is missing. It cannot be installed. */
  notConnected?: string;
}

export type JsonHookEvent =
  | 'pre_tool_use'
  | 'post_tool_use'
  | 'on_swarm_complete'
  | 'on_browser_verify';

export interface KeplerJsonHook {
  id: string;
  name: string;
  description?: string;
  event: JsonHookEvent;
  matcher: string;
  actionType: 'append_audit' | 'inject_note' | 'webhook_post';
  targetUrl?: string;
  note?: string;
  enabled: boolean;
  lastTriggeredAt?: string;
  triggerCount: number;
  createdAt: string;
  updatedAt: string;
}

export interface LiveBrowserInspectResult {
  url: string;
  finalUrl: string;
  ok: boolean;
  statusCode: number;
  statusText: string;
  latencyMs: number;
  contentType: string;
  title: string;
  metaDescription: string;
  canonicalUrl?: string;
  robotsMeta?: string;
  robotsTxtStatus?: number;
  robotsTxtAllowsAll?: boolean;
  iframeBlocked: boolean;
  framePolicyHeader?: string;
  headings: Array<{ level: 'h1' | 'h2' | 'h3'; text: string }>;
  imageAudit: {
    total: number;
    missingAlt: number;
    placeholderSuspects: string[];
  };
  linkCount: number;
  scriptCount: number;
  visibleTextPreview: string;
  issues: Array<{ severity: 'error' | 'warn' | 'info'; message: string }>;
  checkedAt: string;
  chromeMcpAvailable?: boolean;
}

export interface ChromeDevToolsMcpStatus {
  installed: boolean;
  enabled: boolean;
  command: string;
  status: 'installed' | 'connected' | 'error' | 'missing';
  tools: string[];
  lastTestedAt?: string;
  lastError?: string;
}

export interface SwarmSubagentProgress {
  id: string;
  title: string;
  role: string;
  verticalCode: string;
  status: 'running' | 'completed' | 'failed';
  verdict?: 'PASS' | 'WARN' | 'NEEDS_REVIEW';
  summary?: string;
  startedAt: string;
  finishedAt?: string;
}

export interface SwarmBoardMessage {
  id: string;
  author: string;
  verticalCode: string;
  kind: 'coordinator' | 'claim' | 'finding' | 'handoff' | 'verdict';
  text: string;
  timestamp: string;
}

export interface RepoStudyInsightRecord {
  id: string;
  category: 'best_practice' | 'architecture' | 'lesson' | 'security';
  title: string;
  detail: string;
  evidencePaths: string[];
  confidence: number;
  ingestedMemoryId?: string;
}

export interface RepoStudyReportRecord {
  id: string;
  projectId?: string;
  repositoryId?: string;
  repoLabel: string;
  sourceUrl?: string;
  rootDir: string;
  scannedFiles: number;
  languages: Record<string, number>;
  stackSignals: string[];
  insights: RepoStudyInsightRecord[];
  aiSummary?: string;
  createdAt: string;
  createdBy: string;
}

export const BUILTIN_DYNAMIC_MODELS: Array<{
  id: string;
  label: string;
  provider: 'auto' | 'gemini';
  summary: string;
}> = [
  {
    id: 'auto',
    label: 'Auto (Bench)',
    provider: 'auto',
    summary: 'Dynamic Systemone Bench routing across configured providers and active vertical rules',
  },
  {
    id: 'gemini-4-hydrogen',
    label: 'Gemini 4 Hydrogen',
    provider: 'gemini',
    summary: 'High-capability coding, architecture, and deep reasoning model',
  },
  {
    id: 'gemini-3.1-flash-lite',
    label: 'Gemini 3.1 Flash-Lite',
    provider: 'gemini',
    summary: 'Low-latency model for quick checks, triage, and summaries',
  },
];

export const CURATED_MCP_CATALOG: CuratedMcpCatalogItem[] = [
  {
    slug: 'chrome-devtools-mcp',
    name: 'Chrome DevTools MCP',
    description: 'Reliable browser automation, live DOM tree inspection, console/network capture, and Core Web Vitals profiling.',
    transport: 'stdio',
    defaultCommand: 'npx -y chrome-devtools-mcp@latest',
    category: 'browser',
    tools: ['navigate_page', 'take_snapshot', 'take_screenshot', 'list_console_messages', 'list_network_requests'],
    mcpAppSpec: 'SEP-1865',
  },
  {
    slug: 'firebase-mcp',
    name: 'Firebase Official MCP',
    description: 'Prototype, deploy, and inspect Firestore security rules, Auth users, Hosting, and Cloud Functions.',
    transport: 'stdio',
    defaultCommand: 'npx -y firebase-tools@latest mcp',
    category: 'ops',
    tools: ['firebase_get_environment', 'firebase_get_security_rules', 'firebase_read_resources', 'firebase_deploy'],
    secretEnvVar: 'FIREBASE_TOKEN',
  },
  {
    slug: 'gcp-mcp',
    name: 'Google Cloud Developer MCP',
    description: 'Runs gcloud commands on your projects, with the sign-in of the gcloud on this machine.',
    transport: 'stdio',
    defaultCommand: 'npx -y @google-cloud/gcloud-mcp',
    category: 'ops',
    tools: ['run_gcloud_command'],
    secretEnvVar: 'GOOGLE_APPLICATION_CREDENTIALS',
  },
  {
    slug: 'cloudflare-mcp',
    name: 'Cloudflare Workers & Edge MCP',
    description: 'Build, deploy, and inspect Cloudflare Workers, KV, D1 SQL, R2 buckets, and Pages routes.',
    transport: 'http',
    defaultEndpointUrl: 'https://bindings.mcp.cloudflare.com/mcp',
    category: 'ops',
    tools: ['workers_list', 'd1_query', 'kv_list', 'r2_buckets'],
    secretEnvVar: 'CLOUDFLARE_API_TOKEN',
  },
  {
    slug: 'figma-mcp',
    name: 'Figma Design Context MCP',
    description: 'Turn Figma frames, components, and CSS design tokens directly into clean responsive code.',
    transport: 'http',
    defaultEndpointUrl: 'https://mcp.figma.com/mcp',
    category: 'docs',
    tools: ['get_figma_data', 'get_design_tokens', 'download_figma_images'],
    secretEnvVar: 'FIGMA_ACCESS_TOKEN',
  },
  {
    slug: 'stripe-mcp',
    name: 'Stripe Payments & Billing MCP',
    description: 'Manage testmode/live customers, subscriptions, prices, invoices, and webhook payloads safely.',
    transport: 'http',
    defaultEndpointUrl: 'https://mcp.stripe.com',
    category: 'ops',
    tools: ['list_customers', 'list_subscriptions', 'create_payment_link', 'list_invoices'],
    secretEnvVar: 'STRIPE_SECRET_KEY',
  },
  {
    slug: 'supabase-mcp',
    name: 'Supabase Postgres & Auth MCP',
    description: 'Query Supabase tables, inspect RLS policies, generate TypeScript types, and manage edge functions.',
    transport: 'http',
    defaultEndpointUrl: 'https://mcp.supabase.com/mcp',
    category: 'data',
    tools: ['execute_sql', 'list_tables', 'get_logs', 'deploy_edge_function'],
    secretEnvVar: 'SUPABASE_ACCESS_TOKEN',
  },
  {
    slug: 'vercel-mcp',
    name: 'Vercel Cloud & Deployments MCP',
    description: 'Inspect Vercel deployments, build logs, preview URLs, and environment variables.',
    transport: 'http',
    defaultEndpointUrl: 'https://mcp.vercel.com',
    category: 'ops',
    tools: ['list_deployments', 'get_deployment_logs', 'list_projects'],
    secretEnvVar: 'VERCEL_TOKEN',
  },
  {
    slug: 'aws-mcp',
    name: 'AWS Cloud Control & Docs MCP',
    description: 'Asks AWS about its services and runs its commands, with the AWS sign-in of this machine.',
    transport: 'stdio',
    defaultCommand: 'uvx awslabs.aws-api-mcp-server@latest',
    category: 'ops',
    tools: ['suggest_aws_commands', 'call_aws'],
    secretEnvVar: 'AWS_ACCESS_KEY_ID',
  },
  {
    slug: 'linear-mcp',
    name: 'Linear Issues & Roadmap MCP',
    description: 'Create, triage, and link agent execution runs with Linear engineering issues and cycles.',
    transport: 'http',
    defaultEndpointUrl: 'https://mcp.linear.app/mcp',
    category: 'code',
    tools: ['list_issues', 'create_issue', 'update_issue', 'list_cycles'],
    secretEnvVar: 'LINEAR_API_KEY',
  },
  {
    slug: 'n8n-mcp',
    name: 'n8n Workflow Automation MCP',
    description: 'Build, test, validate, and trigger n8n workflow graphs directly from agent missions.',
    transport: 'stdio',
    defaultCommand: 'npx -y n8n-mcp',
    category: 'ops',
    tools: ['search_nodes', 'get_node', 'validate_node', 'validate_workflow'],
    secretEnvVar: 'N8N_API_KEY',
  },
  {
    slug: 'github-mcp',
    name: 'GitHub MCP Server',
    description: 'Search code, inspect pull requests, review diffs, and manage issues across repositories.',
    transport: 'http',
    defaultEndpointUrl: 'https://api.githubcopilot.com/mcp/',
    category: 'code',
    tools: ['search_repositories', 'get_file_contents', 'create_pull_request', 'list_issues'],
    secretEnvVar: 'GITHUB_TOKEN',
  },
  {
    slug: 'filesystem-mcp',
    name: 'Workspace Filesystem MCP',
    description: 'Scoped read/write/search operations confined to the active project root.',
    transport: 'stdio',
    defaultCommand: 'npx -y @modelcontextprotocol/server-filesystem .',
    category: 'code',
    tools: ['read_file', 'write_file', 'list_directory', 'search_files'],
  },
  {
    slug: 'playwright-mcp',
    name: 'Playwright Browser MCP',
    description: 'Headless Chromium navigation, DOM inspection, console log capture, and visual verification.',
    transport: 'stdio',
    defaultCommand: 'npx -y @playwright/mcp@latest',
    category: 'browser',
    tools: ['browser_navigate', 'browser_snapshot', 'browser_click', 'browser_console_messages'],
  },
  {
    slug: 'postgres-mcp',
    name: 'PostgreSQL Read/Inspect MCP',
    description: 'Reads the tables of a database and runs SQL on it. Give it a user that can only read.',
    transport: 'stdio',
    defaultCommand: 'npx -y @bytebase/dbhub@latest --transport stdio',
    category: 'data',
    tools: ['search_objects', 'execute_sql'],
    secretEnvVar: 'DSN',
  },
  {
    slug: 'fetch-mcp',
    name: 'HTTP Fetch & Docs MCP',
    description: 'Reads a web page or a document and gives it as text.',
    transport: 'stdio',
    defaultCommand: 'uvx mcp-server-fetch',
    category: 'docs',
    tools: ['fetch'],
  },
  {
    slug: 'memory-graph-mcp',
    name: 'Knowledge Graph Memory MCP',
    description: 'Persistent entity and architectural relation graph across agent sessions.',
    transport: 'stdio',
    defaultCommand: 'npx -y @modelcontextprotocol/server-memory',
    category: 'memory',
    tools: ['create_entities', 'create_relations', 'search_nodes'],
  },
  {
    slug: 'context7-docs-mcp',
    name: 'Context7 Library Docs MCP',
    description: 'Up-to-date framework and SDK reference docs directly injected into agent prompts.',
    transport: 'http',
    defaultEndpointUrl: 'https://mcp.context7.com/mcp',
    category: 'docs',
    tools: ['resolve-library-id', 'query-docs'],
  },
  {
    slug: 'sequential-thinking-mcp',
    name: 'Sequential Thinking MCP',
    description: 'Structured multi-step hypothesis verification and root-cause decomposition.',
    transport: 'stdio',
    defaultCommand: 'npx -y @modelcontextprotocol/server-sequential-thinking',
    category: 'memory',
    tools: ['sequentialthinking'],
  },
  {
    slug: 'sentry-triage-mcp',
    name: 'Sentry Incident Triage MCP',
    description: 'Correlate production stack traces, release regressions, and error spikes.',
    transport: 'http',
    defaultEndpointUrl: 'https://mcp.sentry.dev/mcp',
    category: 'ops',
    tools: ['list_issues', 'get_issue_events', 'get_release_health'],
    secretEnvVar: 'SENTRY_AUTH_TOKEN',
  },
  {
    slug: 'google-developer-knowledge',
    name: 'Google Developer Knowledge MCP',
    description: 'Search the official documentation of Google Search, Cloud, Android, Chrome and Firebase. No key.',
    transport: 'http',
    defaultEndpointUrl: 'https://developerknowledge.googleapis.com/mcp',
    category: 'docs',
    tools: ['search_documents', 'answer_query', 'get_documents'],
  },
];

export const CURATED_PLUGIN_CATALOG: CuratedPluginCatalogItem[] = [
  {
    slug: 'swarm',
    name: 'Swarm',
    publisher: 'antigravity',
    version: '2.0.0',
    description: 'Unlock the power of agent swarms with parallel specialist workers, cross-agent critics, and consensus walkthroughs.',
    category: 'orchestration',
    ecosystem: 'antigravity',
    builtIn: true,
    capabilities: ['parallel_fanout', 'cross_agent_critic', 'swarm_merge', 'browser_qa'],
  },
  {
    slug: 'aaa-ui-studio',
    name: 'AAA UI Studio',
    publisher: 'antigravity',
    version: '1.8.0',
    description: 'Reads the style sheets of a project and says which text cannot be read, where the keyboard gets lost, what never stops moving and what is wider than a phone.',
    category: 'design',
    ecosystem: 'antigravity',
    builtIn: true,
    capabilities: ['contrast_check', 'focus_check', 'motion_check', 'width_check'],
  },
  {
    slug: 'chrome-devtools',
    name: 'Chrome DevTools',
    publisher: 'google',
    version: '1.5.0',
    description: 'Reliable browser automation, in-depth DOM inspection, console/network trace capture, and visual verification.',
    category: 'testing',
    ecosystem: 'antigravity',
    builtIn: true,
    companionMcpSlug: 'chrome-devtools-mcp',
    capabilities: ['dom_inspect', 'console_network_trace', 'perf_trace', 'browser_qa'],
  },
  {
    slug: 'cloudflare',
    name: 'Cloudflare',
    publisher: 'cloudflare',
    version: '1.4.2',
    description: 'Build, deploy and manage applications across Cloudflare Workers, D1, R2, KV, and Pages.',
    category: 'cloud',
    ecosystem: 'cloud',
    setupRequired: true,
    companionMcpSlug: 'cloudflare-mcp',
    secretEnvVar: 'CLOUDFLARE_API_TOKEN',
    setupHint: 'Add CLOUDFLARE_API_TOKEN to connect Cloudflare Workers, D1, and Pages.',
    capabilities: ['workers_deploy', 'd1_sql', 'r2_storage', 'edge_logs'],
  },
  {
    slug: 'elephant-goldfish-model',
    name: 'Elephant-Goldfish Model',
    publisher: 'antigravity',
    version: '1.2.0',
    description: 'Develop ideas with context retention across long-horizon architectural memory and fast working turns.',
    category: 'ai',
    ecosystem: 'antigravity',
    builtIn: true,
    capabilities: ['long_horizon_memory', 'fast_working_context', 'context_compaction'],
  },
  {
    slug: 'figma',
    name: 'Figma',
    publisher: 'figma',
    version: '1.6.0',
    description: 'Turn Figma designs, design system tokens, and component frames directly into production UI code.',
    category: 'design',
    ecosystem: 'design',
    setupRequired: true,
    companionMcpSlug: 'figma-mcp',
    secretEnvVar: 'FIGMA_ACCESS_TOKEN',
    setupHint: 'Add FIGMA_ACCESS_TOKEN in AES-256-GCM vault to inspect Figma files and design tokens.',
    capabilities: ['figma_to_code', 'token_sync', 'frame_inspect'],
  },
  {
    slug: 'firebase',
    name: 'Firebase',
    publisher: 'google',
    version: '2.1.0',
    description: 'Prototype, build & run modern apps with Firestore security rules, Auth, Cloud Functions, and Hosting.',
    category: 'cloud',
    ecosystem: 'google_cloud',
    companionMcpSlug: 'firebase-mcp',
    secretEnvVar: 'FIREBASE_TOKEN',
    setupHint: 'Configure FIREBASE_TOKEN for automated Firestore rules deploy and Auth checks.',
    capabilities: ['firestore_rules', 'firebase_auth', 'hosting_deploy'],
  },
  {
    slug: 'gemini-api',
    name: 'Gemini API',
    publisher: 'google',
    version: '2.5.0',
    description: 'Build applications and shell workflows powered by Gemini 4 Hydrogen, multimodal vision, and structured outputs.',
    category: 'ai',
    ecosystem: 'google_cloud',
    builtIn: true,
    capabilities: ['gemini_streaming', 'multimodal_vision', 'function_calling'],
  },
  {
    slug: 'google-cloud-developer',
    name: 'Google Cloud Developer',
    publisher: 'google',
    version: '2.0.1',
    description: 'Google Cloud guidance for Cloud Run, Cloud SQL, IAM hardening, Artifact Registry, and Cloud Logging.',
    category: 'cloud',
    ecosystem: 'google_cloud',
    companionMcpSlug: 'gcp-mcp',
    secretEnvVar: 'GOOGLE_APPLICATION_CREDENTIALS',
    setupHint: 'Connect Cloud MCP or ADC credentials for live GCP Cloud Run & Cloud SQL introspection.',
    capabilities: ['cloud_run', 'cloudsql_inspect', 'iam_audit', 'cloud_logging'],
  },
  {
    slug: 'google-developer-knowledge',
    name: 'Google Developer Knowledge',
    publisher: 'google',
    version: '1.3.0',
    description: 'Search and retrieve official Google Developer, Web Platform, Android, and Cloud documentation live.',
    category: 'docs',
    ecosystem: 'google_cloud',
    builtIn: true,
    companionMcpSlug: 'google-developer-knowledge',
    capabilities: ['official_docs_grounding', 'api_migration_check'],
  },
  {
    slug: 'google-health-developer',
    name: 'Google Health Developer',
    publisher: 'google',
    version: '1.1.0',
    description: 'Search and retrieve official FHIR, Health Connect, and compliant clinical API developer guidance.',
    category: 'docs',
    ecosystem: 'google_cloud',
    builtIn: true,
    capabilities: ['fhir_schemas', 'health_connect_docs'],
  },
  {
    slug: 'mobbin',
    name: 'Mobbin',
    publisher: 'mobbin',
    version: '1.0.4',
    description: 'Give your AI agent 600,000+ real-world production mobile & web UI patterns and user flows.',
    category: 'design',
    ecosystem: 'design',
    setupRequired: true,
    secretEnvVar: 'MOBBIN_API_KEY',
    setupHint: 'Add MOBBIN_API_KEY to query verified UI flows during AAA UI design.',
    capabilities: ['ui_reference_search', 'flow_patterns'],
  },
  {
    slug: 'modern-web-guidance',
    name: 'Modern Web Guidance',
    publisher: 'antigravity',
    version: '1.4.0',
    description: 'Keep your coding agent up to date with React 19, Next.js App Router, Baseline CSS, and Core Web Vitals.',
    category: 'language',
    ecosystem: 'antigravity',
    builtIn: true,
    capabilities: ['web_baseline_audit', 'core_web_vitals', 'react_server_patterns'],
  },
  {
    slug: 'n8n',
    name: 'n8n',
    publisher: 'n8n',
    version: '1.3.0',
    description: 'Build, test, and manage n8n automation workflows, webhook triggers, and multi-step integrations.',
    category: 'devops',
    ecosystem: 'devtools',
    defaultDisabled: true,
    companionMcpSlug: 'n8n-mcp',
    secretEnvVar: 'N8N_API_KEY',
    setupHint: 'Set n8n endpoint URL and N8N_API_KEY to sync workflow drafts directly.',
    capabilities: ['workflow_webhooks', 'node_validation', 'automation_deploy'],
  },
  {
    slug: 'stripe',
    name: 'Stripe',
    publisher: 'stripe',
    version: '1.5.0',
    description: 'Accept payments and grow revenue with Stripe Checkout, Billing subscriptions, and verified webhook handlers.',
    category: 'api',
    ecosystem: 'cloud',
    setupRequired: true,
    companionMcpSlug: 'stripe-mcp',
    secretEnvVar: 'STRIPE_SECRET_KEY',
    setupHint: 'Configure STRIPE_SECRET_KEY in vault for live Stripe MCP & webhook verification.',
    capabilities: ['stripe_checkout', 'webhook_signatures', 'billing_portal'],
  },
  {
    slug: 'aws-cloud-control',
    name: 'AWS Cloud Control',
    publisher: 'aws',
    version: '1.4.0',
    description: 'Inspect AWS ECS, Lambda, S3, CloudWatch logs, and CDK/Terraform templates with least-privilege IAM checks.',
    category: 'cloud',
    ecosystem: 'cloud',
    setupRequired: true,
    companionMcpSlug: 'aws-mcp',
    secretEnvVar: 'AWS_ACCESS_KEY_ID',
    setupHint: 'Configure AWS_ACCESS_KEY_ID or connect AWS MCP server for live AWS Cloud introspection.',
    capabilities: ['cloudwatch_logs', 'iam_least_privilege', 'cdk_inspect'],
  },
  {
    slug: 'vercel',
    name: 'Vercel Deploy & Edge',
    publisher: 'vercel',
    version: '1.3.2',
    description: 'Monitor Vercel preview deployments, edge middleware, serverless logs, and domain rollbacks.',
    category: 'cloud',
    ecosystem: 'cloud',
    setupRequired: true,
    companionMcpSlug: 'vercel-mcp',
    secretEnvVar: 'VERCEL_TOKEN',
    setupHint: 'Add VERCEL_TOKEN to inspect deployments and preview environments.',
    capabilities: ['preview_deployments', 'build_logs', 'edge_config'],
  },
  {
    slug: 'supabase',
    name: 'Supabase Studio & SQL',
    publisher: 'supabase',
    version: '1.4.0',
    description: 'Manage Supabase Postgres tables, Row-Level Security policies, Auth, Storage, and Edge Functions.',
    category: 'database',
    ecosystem: 'cloud',
    setupRequired: true,
    companionMcpSlug: 'supabase-mcp',
    secretEnvVar: 'SUPABASE_ACCESS_TOKEN',
    setupHint: 'Add SUPABASE_ACCESS_TOKEN to connect Supabase MCP and RLS audits.',
    capabilities: ['rls_policy_audit', 'sql_inspect', 'edge_functions'],
  },
  {
    slug: 'neon-postgres',
    name: 'Neon Serverless Postgres',
    publisher: 'neon',
    version: '1.1.0',
    description: 'Database branching, connection pooling diagnostics, and zero-downtime Postgres migration verification.',
    category: 'database',
    ecosystem: 'cloud',
    companionMcpSlug: 'postgres-mcp',
    secretEnvVar: 'NEON_API_KEY',
    capabilities: ['db_branching', 'sql_lint', 'schema_diff'],
  },
  {
    slug: 'linear',
    name: 'Linear Issue Sync',
    publisher: 'linear',
    version: '1.2.4',
    description: 'Link Swarm missions and PRs directly to Linear issues, triage backlogs, and sync engineering status.',
    category: 'devops',
    ecosystem: 'devtools',
    setupRequired: true,
    companionMcpSlug: 'linear-mcp',
    secretEnvVar: 'LINEAR_API_KEY',
    setupHint: 'Add LINEAR_API_KEY to synchronize issues and mission cycles.',
    capabilities: ['issue_sync', 'cycle_triage'],
  },
  {
    slug: 'typescript-language-pack',
    name: 'TypeScript & React Language Pack',
    publisher: 'kepler',
    version: '1.4.0',
    description: 'Workspace symbol index, hover signatures, and strict tsconfig diagnostics.',
    category: 'language',
    ecosystem: 'devtools',
    capabilities: ['symbol_hover', 'go_to_definition', 'typecheck_workspace'],
  },
  {
    slug: 'vitest-runner',
    name: 'Vitest Focused Test Runner',
    publisher: 'kepler',
    version: '1.2.0',
    description: 'Run targeted unit and integration tests for the currently open file or module.',
    category: 'testing',
    ecosystem: 'devtools',
    capabilities: ['run_file_tests', 'coverage_summary'],
  },
  {
    slug: 'eslint-strict-guard',
    name: 'ESLint & Code Quality Guard',
    publisher: 'kepler',
    version: '1.1.0',
    description: 'Static rule enforcement for React hooks, async safety, and dead code detection.',
    category: 'lint',
    ecosystem: 'devtools',
    capabilities: ['lint_file', 'quick_fix'],
  },
  {
    slug: 'git-lens-provenance',
    name: 'Git Blame & Commit Provenance',
    publisher: 'kepler',
    version: '1.3.0',
    description: 'Inline line-by-line blame annotations, PR links, and commit history inspection.',
    category: 'git',
    ecosystem: 'devtools',
    capabilities: ['git_blame_file', 'commit_history'],
  },
  {
    slug: 'owasp-secret-scanner',
    name: 'OWASP & Secret Leak Scanner',
    publisher: 'kepler',
    version: '1.0.2',
    description: 'Detect hardcoded tokens, unsafe sinks, path traversal, and SSRF patterns before commit.',
    category: 'security',
    ecosystem: 'devtools',
    capabilities: ['security_scan_file', 'secret_audit'],
  },
  {
    slug: 'sql-schema-inspector',
    name: 'SQL & Drizzle Migration Inspector',
    publisher: 'kepler',
    version: '1.1.5',
    description: 'Reads the SQL migrations of a project and says what loses rows, what fails on a table that is not empty, and what stops the program still running.',
    category: 'database',
    ecosystem: 'devtools',
    capabilities: ['migration_check'],
  },
  {
    slug: 'openapi-rest-explorer',
    name: 'OpenAPI & REST Contract Explorer',
    publisher: 'kepler',
    version: '1.0.8',
    description: 'Reads the OpenAPI documents of a project and says what a client would trip on: names used twice, path parameters nobody declares, links that lead nowhere.',
    category: 'api',
    ecosystem: 'devtools',
    capabilities: ['contract_check'],
  },
  {
    slug: 'docker-compose-companion',
    name: 'Docker & Container Companion',
    publisher: 'kepler',
    version: '1.2.1',
    description: 'Reads the Dockerfiles and compose files of a project and says what is open to others, which secrets are written down, and what changes by itself between two builds.',
    category: 'devops',
    ecosystem: 'devtools',
    capabilities: ['dockerfile_check', 'compose_check'],
  },
  {
    slug: 'rust-analyzer-bridge',
    name: 'Rust Analyzer Workspace Bridge',
    publisher: 'kepler',
    version: '1.0.4',
    description: 'Cargo check diagnostics, trait resolution, and symbol jump for Rust backends.',
    category: 'language',
    ecosystem: 'devtools',
    capabilities: ['rust_check', 'go_to_definition'],
  },
  {
    slug: 'playwright-trace-viewer',
    name: 'Playwright QA & Trace Companion',
    publisher: 'kepler',
    version: '1.1.0',
    description: 'Attach browser screenshots, DOM snapshots, and network assertions to review artifacts.',
    category: 'testing',
    ecosystem: 'devtools',
    companionMcpSlug: 'playwright-mcp',
    capabilities: ['browser_qa', 'visual_diff'],
  },
  // Official Claude / Anthropic Ecosystem
  {
    slug: 'claude-code-mcp',
    name: 'Claude Code Agent Bridge',
    publisher: 'anthropic',
    version: '1.4.0',
    description: 'Official Anthropic Claude Code workflow conventions, CLAUDE.md memory sync, and agentic tool hooks.',
    category: 'orchestration',
    ecosystem: 'anthropic',
    setupRequired: true,
    secretEnvVar: 'ANTHROPIC_API_KEY',
    setupHint: 'Add ANTHROPIC_API_KEY in AES-256-GCM vault to enable direct Anthropic Claude execution routes.',
    docsUrl: 'https://docs.anthropic.com/en/docs/claude-code/overview',
    capabilities: ['claude_md_sync', 'subagent_hooks', 'code_refactor'],
  },
  {
    slug: 'anthropic-skills-pack',
    name: 'Anthropic Official Skills Pack',
    publisher: 'anthropic',
    version: '1.2.0',
    description: 'Two skills by Anthropic, installed together: designing an interface, and writing a document with the person who needs it.',
    category: 'ai',
    ecosystem: 'anthropic',
    docsUrl: 'https://github.com/anthropics/skills',
    capabilities: ['frontend_design', 'doc_coauthoring'],
  },
  {
    slug: 'claude-computer-use',
    name: 'Claude Browser & Computer Use Guard',
    publisher: 'anthropic',
    version: '1.1.0',
    description: 'Structured browser interaction guardrails, step verification, and visual diff checkpoints for web QA.',
    category: 'testing',
    ecosystem: 'anthropic',
    companionMcpSlug: 'chrome-devtools-mcp',
    docsUrl: 'https://docs.anthropic.com/en/docs/agents-and-tools/computer-use',
    capabilities: ['visual_verification', 'safe_click_policy', 'dom_assert'],
  },
  // Official OpenAI Ecosystem
  {
    slug: 'openai-codex-agent',
    name: 'OpenAI Codex CLI & Sandbox',
    publisher: 'openai',
    version: '1.3.0',
    description: 'Official OpenAI Codex agent workflow, AGENTS.md contract enforcement, and structured patch verification.',
    category: 'orchestration',
    ecosystem: 'openai',
    setupRequired: true,
    secretEnvVar: 'OPENAI_API_KEY',
    setupHint: 'Add OPENAI_API_KEY in AES-256-GCM vault to route specialist turns via OpenAI Codex / GPT models.',
    docsUrl: 'https://github.com/openai/codex',
    capabilities: ['agents_md_sync', 'patch_apply', 'test_driven_loop'],
  },
  {
    slug: 'openai-agents-sdk',
    name: 'OpenAI Agents SDK Patterns',
    publisher: 'openai',
    version: '1.1.5',
    description: 'Multi-agent handoffs, guardrails, structured outputs, and tracing spans aligned with OpenAI Agents SDK.',
    category: 'ai',
    ecosystem: 'openai',
    docsUrl: 'https://openai.github.io/openai-agents-python/',
    capabilities: ['agent_handoffs', 'guardrail_hooks', 'trace_spans'],
  },
  {
    slug: 'openai-skills-pack',
    name: 'OpenAI Official Skills Pack',
    publisher: 'openai',
    version: '1.0.4',
    description: 'Two skills by OpenAI, installed together: defining a goal that can be measured, and working on PDF files.',
    category: 'docs',
    ecosystem: 'openai',
    docsUrl: 'https://github.com/openai/skills',
    capabilities: ['define_goal', 'pdf'],
  },
  // Official MCP Market / SEP-1865 Apps
  {
    slug: 'mcp-apps-sep1865',
    name: 'MCP Apps Runtime (SEP-1865)',
    publisher: 'modelcontextprotocol',
    version: '1.0.0',
    description: 'Open-standard MCP Apps (SEP-1865) interactive tool UI protocol and registry server discovery.',
    category: 'api',
    ecosystem: 'mcp_market',
    docsUrl: 'https://registry.modelcontextprotocol.io',
    capabilities: ['mcp_sep1865', 'mcp_registry_search', 'tool_ui_cards'],
  },
];

export const ANTIGRAVITY_DEFAULT_INSTALLED_SLUGS: readonly string[] = [
  'aaa-ui-studio',
  'chrome-devtools',
  'cloudflare',
  'elephant-goldfish-model',
  'figma',
  'firebase',
  'gemini-api',
  'google-cloud-developer',
  'google-developer-knowledge',
  'google-health-developer',
  'mobbin',
  'modern-web-guidance',
  'n8n',
  'stripe',
  'swarm',
];

export const CURATED_OFFICIAL_SKILLS_CATALOG: OfficialSkillCatalogItem[] = [
  {
    slug: 'swarm-coordinator-playbook',
    name: 'Swarm Coordinator & Message Board',
    publisher: 'antigravity',
    source: 'antigravity',
    description: 'Decompose complex tasks into parallel worker & independent verifier subagents communicating via a shared Message Board.',
    tags: ['swarm', 'parallel', 'verification', 'antigravity'],
    docsUrl: 'https://antigravity.google/docs/swarm/',
    markdownBody:
      '# Swarm Coordinator Playbook\n\n1. Partition the objective into independent slices (Architecture/Implementation, TypeScript Review, Security Review, and Live Browser Verification when URLs or UI are involved).\n2. Publish clear task claims on the Shared Swarm Message Board before editing or auditing.\n3. Each specialist posts evidence-backed findings and a PASS/WARN/NEEDS_REVIEW verdict.\n4. Synthesize one cohesive Walkthrough resolving contradictions before presenting to the user.',
  },
  {
    slug: 'chrome-devtools-live-qa',
    name: 'Chrome DevTools Live Browser QA',
    publisher: 'google',
    source: 'google',
    description: 'Verify live deployments via Chrome DevTools MCP & HTTP/DOM audit: status codes, SEO metadata, robots.txt, and image hygiene.',
    tags: ['browser', 'chrome-devtools', 'seo', 'qa'],
    docsUrl: 'https://antigravity.google/docs/browser/',
    markdownBody:
      '# Chrome DevTools Live Browser QA\n\n- Always verify HTTP status, final redirected URL, latency, `<title>`, meta description, and `/robots.txt`.\n- Flag missing image `alt` attributes or placeholder copy (`lorem`, `illustrazione`, `placeholder`).\n- When `X-Frame-Options` or CSP `frame-ancestors` blocks embedding, switch cleanly to the Live DOM Snapshot reader and Chrome DevTools MCP bridge.',
  },
  {
    slug: 'anthropic-mcp-builder',
    name: 'MCP Server Builder (Anthropic Official)',
    publisher: 'anthropic',
    source: 'anthropic',
    description: 'Official Anthropic SKILL.md guide for designing reliable, schema-validated Model Context Protocol servers.',
    tags: ['mcp', 'anthropic', 'typescript', 'tools'],
    rawUrl: 'https://raw.githubusercontent.com/anthropics/skills/main/skills/mcp-builder/SKILL.md',
    docsUrl: 'https://github.com/anthropics/skills',
    markdownBody:
      '# MCP Server Builder\n\n- Define concise, strongly typed JSON schemas for every MCP tool.\n- Return actionable error messages and structured payloads without leaking secrets.\n- Support both stdio (`npx`) and Streamable HTTP transports with strict SSRF and command validation.',
  },
  {
    slug: 'anthropic-frontend-design',
    name: 'Frontend Craftsmanship (Anthropic Official)',
    publisher: 'anthropic',
    source: 'anthropic',
    description: 'Build distinctive, accessible, production-grade web interfaces free of generic boilerplate and visual clutter.',
    tags: ['frontend', 'design', 'accessibility', 'anthropic'],
    rawUrl: 'https://raw.githubusercontent.com/anthropics/skills/main/skills/frontend-design/SKILL.md',
    docsUrl: 'https://github.com/anthropics/skills',
    markdownBody:
      '# Frontend Craftsmanship\n\n- Establish clear typographic hierarchy, consistent spacing tokens, and tabular numbers for telemetry.\n- Eliminate decorative badge clutter and dead buttons; every interactive control must trigger real state or API actions.\n- Validate contrast ratios and responsive behavior across desktop and narrow viewports.',
  },
  {
    slug: 'anthropic-webapp-testing',
    name: 'Webapp Testing & Verification (Anthropic Official)',
    publisher: 'anthropic',
    source: 'anthropic',
    description: 'End-to-end verification playbook for local and production web applications using headless browser checks.',
    tags: ['testing', 'browser', 'playwright', 'anthropic'],
    rawUrl: 'https://raw.githubusercontent.com/anthropics/skills/main/skills/webapp-testing/SKILL.md',
    docsUrl: 'https://github.com/anthropics/skills',
    markdownBody:
      '# Webapp Testing & Verification\n\n- Inspect rendered DOM, console errors, and failed network responses after every UI edit.\n- Exercise real user journeys (forms, drawers, navigation, API round-trips) before declaring completion.',
  },
  {
    slug: 'openai-codex-patch-discipline',
    name: 'Codex Patch & Test Discipline (OpenAI)',
    publisher: 'openai',
    source: 'openai',
    description: 'Minimal surgical diffs, targeted unit test execution, and strict typecheck gates inspired by OpenAI Codex workflows.',
    tags: ['openai', 'codex', 'testing', 'git'],
    docsUrl: 'https://github.com/openai/skills',
    markdownBody:
      '# Codex Patch & Test Discipline\n\n- Read the exact target file before modifying code.\n- Keep diffs focused on the requested behavior; avoid unrelated refactors.\n- Run targeted Vitest suites, TypeScript compilation, and ESLint before handing off.',
  },
  {
    slug: 'openai-security-best-practices',
    name: 'API & Secret Security Hardening (OpenAI)',
    publisher: 'openai',
    source: 'openai',
    description: 'Enforce server-side secret vaults, SSRF guards, parameterized queries, and RBAC across Express and Next.js routes.',
    tags: ['openai', 'security', 'ssrf', 'rbac'],
    docsUrl: 'https://github.com/openai/skills',
    markdownBody:
      '# API & Secret Security Hardening\n\n- Keep all third-party keys encrypted server-side; never expose raw secrets to browser clients.\n- Validate every outbound URL against private/metadata IP ranges and follow redirects safely.\n- Require explicit RBAC permission checks on all mutating routes.',
  },
  {
    slug: 'google-gemini-api-patterns',
    name: 'Gemini API & Structured Outputs (Google)',
    publisher: 'google',
    source: 'google',
    description: 'Official Google `@google/genai` SDK patterns for streaming, function calling, vision, and grounded generation.',
    tags: ['google', 'gemini', 'genai', 'streaming'],
    docsUrl: 'https://ai.google.dev/gemini-api/docs',
    markdownBody:
      '# Gemini API Patterns\n\n- Initialize `GoogleGenAI` strictly on the server side with `process.env.GEMINI_API_KEY`.\n- Stream responses over SSE with clean tool-call loops and graceful fallback on rate limits.',
  },
  {
    slug: 'google-firebase-rules-audit',
    name: 'Firebase & Cloud Run Security Audit (Google)',
    publisher: 'google',
    source: 'google',
    description: 'Verify Firestore security rules, least-privilege IAM bindings, and Cloud Run deployment readiness.',
    tags: ['google', 'firebase', 'cloud-run', 'security'],
    docsUrl: 'https://firebase.google.com/docs/rules',
    markdownBody:
      '# Firebase & Cloud Run Audit\n\n- Never ship open `allow read, write: if true` rules.\n- Enforce strict owner/role checks and schema validation on every document write.',
  },
  {
    slug: 'mcp-market-sep1865-apps',
    name: 'MCP Apps SEP-1865 Integration Guide',
    publisher: 'modelcontextprotocol',
    source: 'mcp_market',
    description: 'Connect Official MCP Registry servers and SEP-1865 MCP Apps into agent toolchains cleanly.',
    tags: ['mcp', 'sep-1865', 'registry', 'open-standard'],
    docsUrl: 'https://registry.modelcontextprotocol.io',
    markdownBody:
      '# MCP Apps (SEP-1865) Integration\n\n- Discover official servers from `registry.modelcontextprotocol.io/v0.1/servers`.\n- Store transport secrets inside the encrypted vault and verify tool lists before enabling autonomous execution.',
  },
];

export function filterCatalogItems<
  T extends { name: string; slug: string; description: string; category?: string },
>(items: readonly T[], query: string, category?: string): T[] {
  const q = query.trim().toLowerCase();
  const cat = category?.trim().toLowerCase();
  return items.filter((item) => {
    if (cat && cat !== 'all' && item.category?.toLowerCase() !== cat) return false;
    if (!q) return true;
    return `${item.name} ${item.slug} ${item.description} ${item.category ?? ''}`.toLowerCase().includes(q);
  });
}

export function mapInsightCategoryToMemoryType(category: RepoStudyInsightRecord['category']): MemoryType {
  switch (category) {
    case 'best_practice':
      return 'best_practice';
    case 'lesson':
      return 'lesson_learned';
    case 'security':
      return 'security_guardrail';
    case 'architecture':
    default:
      return 'architecture';
  }
}

export function dedupeNewInsightsForMemory(
  insights: readonly RepoStudyInsightRecord[],
  existingTitles: Set<string>,
): RepoStudyInsightRecord[] {
  const seen = new Set(Array.from(existingTitles, (t) => t.trim().toLowerCase()));
  const result: RepoStudyInsightRecord[] = [];
  for (const ins of insights) {
    const key = ins.title.trim().toLowerCase();
    if (!key || seen.has(key)) continue;
    seen.add(key);
    result.push(ins);
  }
  return result;
}

export function buildDynamicContextInjectionBlock(input: {
  skills: readonly AgentSkill[];
  mcps: readonly InstalledMcpServer[];
  plugins: readonly InstalledPlugin[];
  bestPractices: readonly MemoryEntry[];
}): string {
  const sections: string[] = [];
  if (input.skills.length > 0) {
    sections.push(
      '### Active Specialist Skills\n' +
        input.skills
          .slice(0, 8)
          .map((s) => `- **${s.name}** (\`${s.slug}\`): ${s.description}${s.markdownBody ? `\n  ${s.markdownBody.slice(0, 400)}` : ''}`)
          .join('\n'),
    );
  }
  if (input.mcps.length > 0) {
    sections.push(
      '### Connected MCP Tool Servers\n' +
        input.mcps
          .slice(0, 8)
          .map((m) => `- **${m.name}** (${m.transport}): tools=[${m.tools.slice(0, 8).join(', ')}]`)
          .join('\n'),
    );
  }
  if (input.plugins.length > 0) {
    sections.push(
      '### Active IDE Plugins\n' +
        input.plugins
          .slice(0, 8)
          .map((p) => `- **${p.name}** v${p.version}: ${p.capabilities.join(', ')}`)
          .join('\n'),
    );
  }
  if (input.bestPractices.length > 0) {
    sections.push(
      '### Repository Best Practices & Lessons Learned\n' +
        input.bestPractices
          .slice(0, 12)
          .map((m) => `- [${m.type}] **${m.title}**: ${m.content.slice(0, 320)}`)
          .join('\n'),
    );
  }
  return sections.join('\n\n');
}
