<template>
  <div class="adminShell">
    <header class="adminTopbar" :inert="anyDialogOpen">
      <div class="adminTopbarTitle">
        <h1>管理后台</h1>
      </div>
      <div class="buttonRow">
        <button type="button" class="ghostButton" :disabled="loading || saving || siteModelsBusy" @click="emit('close')">返回</button>
        <button type="button" :disabled="loading || saving || siteModelsBusy" :aria-busy="loading || siteModelsBusy" @click="reloadCurrentSection">刷新</button>
      </div>
    </header>

    <div class="adminBody" :inert="anyDialogOpen">
      <aside class="adminSidebar">
        <section class="adminNavCard">
          <details class="adminNavDisclosure" :open="navOpen" @toggle="handleNavToggle">
            <summary>模块导航<span class="mutedText">{{ pageLabel }}</span></summary>
            <nav class="adminNavGrid" aria-label="管理后台模块导航">
              <div v-for="group in navGroups" :key="group.title" class="adminNavGroup">
                <span class="adminNavGroupLabel">{{ group.title }}</span>
                <div class="adminNavPills">
                  <a
                    v-for="sec in group.items"
                    :key="sec.id"
                    :href="`/sso/admin/${sec.id}`"
                    :class="['navPillButton', { activeNavPill: activeSection === sec.id }]"
                    :aria-current="activeSection === sec.id ? 'page' : undefined"
                    :aria-disabled="saving ? 'true' : undefined"
                    @click="switchSection($event, sec.id)"
                  >
                    {{ sec.label }}
                  </a>
                </div>
              </div>
            </nav>
          </details>
        </section>
      </aside>

      <main ref="contentRef" class="adminContentGrid">
        <div v-if="errorMessage" class="errorBanner" role="alert">
          <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
            <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
          <span>{{ errorMessage }}</span>
        </div>

        <div v-if="noticeMessage" class="successBanner" aria-live="polite">
          <span>{{ noticeMessage }}</span>
        </div>

        <section
          v-if="activeSection === 'models'"
          class="panelCard upstreamSwitchCard"
          aria-labelledby="modelsHeading"
        >
          <header class="panelHeader">
            <div>
              <h2 id="modelsHeading" tabindex="-1">模型与能力</h2>
            </div>
            <div class="segmentedBar upstreamTenantBar" role="group" aria-label="选择模型目录租户">
              <button
                v-for="tab in upstreamTenantTabs"
                :key="tab.id"
                type="button"
                :aria-pressed="modelTenant === tab.id"
                :class="{ activeSegment: modelTenant === tab.id }"
                :disabled="loading || saving || siteModelsBusy"
                @click="selectModelTenant(tab.id)"
              >
                {{ tab.label }}
              </button>
            </div>
          </header>
        </section>

        <section
          v-if="activeSection === 'models' && modelTenant === 'coda'"
          class="panelCard pricingSyncCard"
          aria-labelledby="pricingSyncHeading"
        >
          <header class="pricingSyncHeader">
            <h2 id="pricingSyncHeading">全局定价来源</h2>
            <span :class="['statusBadge', pricingSyncStatusTone]">{{ pricingSyncStatusLabel }}</span>
          </header>

          <form class="pricingSyncForm" @submit.prevent="submitPricingSourceConfig">
            <label class="pricingSourceField">
              <span>来源渠道</span>
              <select
                v-model="pricingSourceChannelInput"
                :disabled="loading || saving || syncingPricingSource"
              >
                <option value="">未绑定（不提供 Coda Bot 模型）</option>
                <option
                  v-for="ch in channelOptions"
                  :key="ch.id"
                  :value="ch.id"
                  :disabled="!ch.enabled || !ch.accessTokenLast4 || ch.accessTokenLast4 === 'invalid'"
                >
                  {{ ch.name }}{{ !ch.accessTokenLast4 || ch.accessTokenLast4 === 'invalid' ? ' · 缺少访问令牌' : '' }}{{ !ch.enabled ? ' · 已停用' : '' }}
                </option>
              </select>
            </label>
            <label class="pricingRateField" title="每 1 美元上游基础费用折算的积分，默认 1">
              <span>积分 / 美元</span>
              <input
                v-model.trim="pricingSourceRateInput"
                required
                inputmode="numeric"
                pattern="^[1-9][0-9]{0,9}$"
                :disabled="loading || saving || syncingPricingSource"
              />
            </label>
            <div class="buttonRow pricingSyncActions">
              <button
                v-if="hasUnsavedPricingSourceChanges"
                type="button"
                class="ghostButton"
                :disabled="loading || saving || syncingPricingSource"
                @click="resetPricingSourceDraft"
              >
                放弃修改
              </button>
              <button
                v-else-if="pricingSyncState?.sourceChannelId"
                type="button"
                :disabled="loading || saving || syncingPricingSource"
                :aria-busy="syncingPricingSource"
                @click="triggerSyncPricingNow"
              >
                立即同步
              </button>
              <button
                v-if="hasUnsavedPricingSourceChanges"
                type="submit"
                class="primaryButton"
                :disabled="loading || saving || syncingPricingSource || !/^[1-9][0-9]{0,9}$/.test(pricingSourceRateInput)"
                :aria-busy="syncingPricingSource"
              >
                {{ pricingSourceChannelInput ? "保存并同步" : "解除绑定" }}
              </button>
            </div>
          </form>

          <dl v-if="pricingSyncState?.sourceChannelId" class="pricingSyncMeta">
            <div>
              <dt>最近成功同步</dt>
              <dd>{{ formatDateTimeText(pricingSyncState.lastSuccessAt) }}</dd>
            </div>
            <div>
              <dt>最近尝试</dt>
              <dd>{{ formatDateTimeText(pricingSyncState.lastAttemptAt) }}</dd>
            </div>
            <div>
              <dt>已列出</dt>
              <dd>{{ pricingSyncState.counts.listed }}</dd>
            </div>
            <div>
              <dt>可路由</dt>
              <dd>{{ pricingSyncState.counts.routable }}</dd>
            </div>
            <div>
              <dt>未就绪</dt>
              <dd>{{ pricingSyncState.counts.unrouted }}</dd>
            </div>
          </dl>

          <div
            v-if="pricingSyncState?.lastError"
            :class="pricingSyncState.syncStatus === 'failed' || pricingSyncState.syncStatus === 'error' || pricingSyncState.syncStatus === 'sourceInvalid' ? 'errorBanner' : 'infoBanner'"
            :role="pricingSyncState.syncStatus === 'failed' || pricingSyncState.syncStatus === 'error' || pricingSyncState.syncStatus === 'sourceInvalid' ? 'alert' : 'status'"
          >
            <span>{{ pricingSyncState.lastError }}</span>
          </div>

          <div v-if="listedPendingModels.length" class="pendingModelNotice" role="status">
            <span v-if="requiredPendingCount" class="statusBadge toneWarning">需登记 {{ requiredPendingCount }}</span>
            <span v-if="reviewPendingCount" class="statusBadge toneNeutral">待核对 {{ reviewPendingCount }}</span>
            <span>模型能力声明尚未显式登记</span>
            <button type="button" class="ghostButton" @click="openModelReminder">查看清单</button>
          </div>

          <div v-if="capabilityDrifts.length" class="pendingModelNotice" role="status">
            <span class="statusBadge toneWarning">能力变化 {{ capabilityDrifts.length }}</span>
            <span>上游声明的视频分辨率与当前声明不一致</span>
            <button type="button" class="ghostButton" @click="openDriftDialog">查看并同步</button>
          </div>
        </section>

        <section
          v-for="aux in auxSections"
          :key="aux"
          class="panelCard auxConfigCard"
          :aria-labelledby="`${aux}AuxHeading`"
        >
          <header class="panelHeader">
            <div>
              <h2 :id="`${aux}AuxHeading`" tabindex="-1">{{ sectionMetaMap[aux].label }}</h2>
            </div>
            <div class="buttonRow">
              <button type="button" :disabled="loading || saving || !auxData[aux]" @click="openSingletonEditor(aux)">
                编辑配置
              </button>
            </div>
          </header>
          <div v-if="auxData[aux]" class="summaryDlGrid">
            <button
              v-for="entry in summaryEntriesFor(aux, auxData[aux])"
              :key="entry.label"
              type="button"
              class="summaryCardItem interactiveSummaryCard"
              :disabled="loading || saving"
              @click="openSingletonEditor(aux)"
            >
              <span class="mutedText">{{ entry.label }}</span>
              <strong class="codeBadge">{{ entry.value }}</strong>
            </button>
          </div>
          <p v-else class="mutedText">正在加载数据…</p>
        </section>

        <telemetryPanel v-if="activeSection === 'telemetry'" ref="telemetryPanelRef" />

        <siteModelsPanel
          v-else-if="activeSection === 'models' && modelTenant !== 'coda'"
          ref="siteModelsPanelRef"
          :tenant="modelTenant"
          v-model:busy="siteModelsBusy"
          v-model:dialogOpen="siteModelsDialogOpen"
          @notice="noticeMessage = $event"
          @error="errorMessage = $event"
        />

        <template v-else-if="activeSection === 'upstreams'">
          <section class="panelCard upstreamSwitchCard" aria-labelledby="upstreamsHeading">
            <header class="panelHeader">
              <div>
                <h2 id="upstreamsHeading" tabindex="-1">上游与分组</h2>
              </div>
              <div class="segmentedBar upstreamTenantBar" role="group" aria-label="选择上游租户">
                <button
                  v-for="tab in upstreamTenantTabs"
                  :key="tab.id"
                  type="button"
                  :aria-pressed="upstreamTenant === tab.id"
                  :class="{ activeSegment: upstreamTenant === tab.id }"
                  :disabled="loading || saving"
                  @click="selectUpstreamTenant(tab.id)"
                >
                  {{ tab.label }}
                </button>
              </div>
            </header>
          </section>

          <section
            v-if="upstreamTenant === 'coda'"
            class="panelCard adminMainPane"
            aria-labelledby="upstreamChannelsHeading"
          >
            <header class="panelHeader">
              <div>
                <h2 id="upstreamChannelsHeading">上游模型渠道</h2>
              </div>
              <div class="buttonRow">
                <button
                  type="button"
                  class="inkButton"
                  :disabled="loading || saving"
                  @click="startCreateForSection('channels')"
                >
                  新建渠道
                </button>
              </div>
            </header>

            <div class="tableWrap">
              <table class="adminTable">
                <thead>
                  <tr>
                    <th v-for="col in channelTableColumns" :key="col.key" scope="col">{{ col.label }}</th>
                    <th scope="col">操作</th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-if="loading && channelOptions.length === 0">
                    <td :colspan="channelTableColumns.length + 1" class="emptyCell">正在加载数据…</td>
                  </tr>
                  <tr v-else-if="channelOptions.length === 0">
                    <td :colspan="channelTableColumns.length + 1" class="emptyCell">暂无记录</td>
                  </tr>
                  <tr
                    v-for="row in channelTableRows"
                    :key="rowKey(row)"
                    class="editableRow"
                    @click="selectRowForSection('channels', row)"
                  >
                    <td v-for="col in channelTableColumns" :key="col.key">
                      <div v-if="col.key === 'channelCatalogSummary'" class="stackedCell" :title="formatChannelCatalogTooltip(row)">
                        <span>{{ formatChannelCatalogCounts(row) }}</span>
                        <span class="mutedText">{{ formatChannelCatalogTime(row) }}</span>
                      </div>
                      <div v-else-if="col.key === 'channelCatalogStatus'" class="stackedCell" :title="channelCatalogBadge(row).title">
                        <div>
                          <span :class="['statusBadge', channelCatalogBadge(row).tone]">{{ channelCatalogBadge(row).label }}</span>
                        </div>
                        <span v-if="channelCatalogBadge(row).error" class="mutedText catalogErrorText">{{ channelCatalogBadge(row).error }}</span>
                      </div>
                      <span v-else :class="col.mono ? 'codeBadge' : undefined">{{ formatCell(row, col.key) }}</span>
                    </td>
                    <td>
                      <div class="tableActionButtons">
                        <button type="button" :disabled="saving" @click.stop="selectRowForSection('channels', row)">编辑</button>
                        <button
                          type="button"
                          :disabled="saving || Boolean(syncingChannelId)"
                          :aria-busy="syncingChannelId === String(row.id)"
                          @click.stop="refreshChannelCatalog(row)"
                        >
                          刷新目录
                        </button>
                      </div>
                    </td>
                  </tr>
                </tbody>
              </table>
            </div>
          </section>

          <section
            v-else
            class="panelCard siteSettingsCard"
            aria-labelledby="upstreamSiteSettingsHeading"
          >
            <header class="panelHeader">
              <div>
                <h2 id="upstreamSiteSettingsHeading">{{ `${tenantLabels[upstreamTenant]} 站点运行参数` }}</h2>
                <p class="mutedText">控制网关发往该站点的分组请求头及未声明模型的目录过滤策略。</p>
              </div>
              <div class="siteSettingsMetaRow">
                <span class="statusBadge toneNeutral">
                  {{ currentSiteLoginMode === "partner" ? "合作站点 OAuth" : "站点凭据模式" }}
                </span>
                <span v-if="currentSiteSettings && currentSiteSettings.revision !== '0'" class="codeBadge">
                  参数 v{{ currentSiteSettings.revision }}
                </span>
              </div>
            </header>

            <form v-if="currentSiteSettings" class="siteSettingsForm" @submit.prevent="submitSiteSettingsSave">
              <fieldset class="siteHeaderFieldset">
                <legend class="siteFieldLegend">网关分组请求头</legend>
                <div class="siteHeaderCheckList">
                  <div class="siteHeaderCheckRow">
                    <span class="codeBadge">X-Coda-Group</span>
                    <span class="mutedText">固定使用合作站点协议标准请求头</span>
                  </div>
                </div>
              </fieldset>

              <div class="siteSwitchBlock">
                <switchField
                  v-model="siteSettingsDraftDeclaredOnly"
                  label="仅列出已声明模型"
                  :disabled="loading || saving || savingSiteSettings"
                />
                <p class="mutedText">
                  开启时仅向用户列出已在「模型与能力」中显式声明且启用的站点模型；关闭时允许列出该站点全部可用模型，未声明模型按兼容层通用推导规格放行。
                </p>
                <div
                  v-if="!currentSiteSettings.declaredModelsOnly && siteSettingsDraftDeclaredOnly"
                  class="siteTransitionNotice"
                  role="status"
                >
                  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                    <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                    <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
                  </svg>
                  <span>保存后，未在「模型与能力」显式声明的站点观察模型将从用户目录及下方分组模型数中过滤。</span>
                </div>
              </div>

              <div v-if="hasUnsavedSiteSettingsChanges" class="buttonRow">
                <button
                  type="button"
                  class="ghostButton"
                  :disabled="loading || saving || savingSiteSettings"
                  @click="resetSiteSettingsDraft"
                >
                  放弃修改
                </button>
                <button
                  type="submit"
                  class="inkButton"
                  :disabled="loading || saving || savingSiteSettings"
                  :aria-busy="savingSiteSettings"
                >
                  保存参数
                </button>
              </div>
            </form>
            <p v-else class="mutedText">正在加载站点运行参数…</p>
          </section>

          <section class="panelCard adminMainPane" aria-labelledby="upstreamGroupsHeading">
            <header class="panelHeader">
              <div>
                <h2 id="upstreamGroupsHeading">
                  {{ upstreamTenant === "coda" ? "计费分组与路由策略" : `${tenantLabels[upstreamTenant]} 分组与路由策略` }}
                </h2>
              </div>
              <div class="buttonRow">
                <label class="modelSearchFilter">
                  <span>搜索分组</span>
                  <input
                    v-model.trim="upstreamGroupSearch"
                    type="search"
                    placeholder="分组名称或标识"
                    :disabled="loading"
                  />
                </label>
                <button
                  v-if="upstreamTenant === 'coda'"
                  type="button"
                  class="inkButton"
                  :disabled="loading || saving"
                  @click="startCreateForSection('groups')"
                >
                  新建分组
                </button>
                <button
                  v-else
                  type="button"
                  class="inkButton"
                  :disabled="loading || saving"
                  @click="openCreateSitePolicyModal"
                >
                  新增分组策略
                </button>
              </div>
            </header>

            <div class="tableWrap">
              <table class="adminTable">
                <thead>
                  <tr>
                    <th v-for="col in upstreamGroupColumns" :key="col.key" scope="col">{{ col.label }}</th>
                    <th scope="col">操作</th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-if="loading && filteredGroupPolicyRows.length === 0">
                    <td :colspan="upstreamGroupColumns.length + 1" class="emptyCell">正在加载数据…</td>
                  </tr>
                  <tr v-else-if="filteredGroupPolicyRows.length === 0">
                    <td :colspan="upstreamGroupColumns.length + 1" class="emptyCell">暂无记录</td>
                  </tr>
                  <tr
                    v-for="item in filteredGroupPolicyRows"
                    :key="item.id"
                    class="editableRow"
                    @click="openPolicyModal(item)"
                  >
                    <td v-for="col in upstreamGroupColumns" :key="col.key">
                      <div v-if="col.key === 'codaGroupName'" class="stackedCell" :title="item.groupKey">
                        <span>{{ item.label || item.groupKey }}</span>
                        <span class="mutedText">{{ item.groupKey.slice(0, 8) }}…</span>
                      </div>
                      <span v-else-if="col.key === 'groupKey'" class="codeBadge">{{ item.groupKey }}</span>
                      <span v-else-if="col.key === 'groupRatio'" class="codeBadge">{{ formatCell(asRecord(item), "groupRatio") }}</span>
                      <span v-else-if="col.key === 'siteRatio'" class="codeBadge">{{ formatSiteGroupRatio(item) }}</span>
                      <div v-else-if="col.key === 'siteCeiling' && item.siteCeiling !== 'unknown' && item.siteCeilingObservedAt" class="stackedCell">
                        <span :class="['statusBadge', siteCeilingMeta(item).tone]">{{ siteCeilingMeta(item).label }}</span>
                        <span class="mutedText">来自用户实时权益，观察于 {{ formatDateTimeText(item.siteCeilingObservedAt) }}</span>
                      </div>
                      <span v-else-if="col.key === 'siteCeiling'" :class="['statusBadge', siteCeilingMeta(item).tone]">
                        {{ siteCeilingMeta(item).label }}
                      </span>
                      <div v-else-if="col.key === 'assignmentSummary'" class="stackedCell" :title="formatGroupAssignmentDetail(asRecord(item))">
                        <span>{{ formatCell(asRecord(item), "assignmentSummary") }}</span>
                        <span class="mutedText">{{ formatGroupAssignmentDetail(asRecord(item)) }}</span>
                      </div>
                      <switchField
                        v-else-if="col.key === 'policyVisible'"
                        class="tableSwitch"
                        :label="`向用户显示 ${item.label || item.groupKey}`"
                        :modelValue="!item.policy.hidden"
                        :disabled="loading || saving"
                        @click.stop
                        @update:modelValue="togglePolicyVisibility(item, $event)"
                      />
                      <div v-else-if="col.key === 'policyEndpoints'" class="stackedCell" :title="formatPolicyEndpointDetail(item)">
                        <span>{{ formatPolicyEndpointSummary(item) }}</span>
                        <span v-if="formatPolicyEndpointSubtext(item)" class="mutedText">{{ formatPolicyEndpointSubtext(item) }}</span>
                      </div>
                      <span v-else-if="col.key === 'policyPreferred'">{{ formatPolicyPreferred(item) }}</span>
                      <div v-else-if="col.key === 'policyModelCount'" class="stackedCell">
                        <span class="codeBadge">{{ item.modelCount === null ? "-" : item.modelCount }}</span>
                        <span v-if="item.policy.modelFilterMode !== 'all'" class="mutedText">
                          {{ item.policy.modelFilterMode === "allow" ? `仅允许 ${item.policy.modelFilter.length}` : `排除 ${item.policy.modelFilter.length}` }}
                        </span>
                        <span v-if="item.activeModelOverrideCount > 0" class="mutedText">
                          隐藏 {{ item.activeModelOverrideCount }}
                        </span>
                      </div>
                      <span v-else-if="col.key === 'lastSeenAt'">{{ item.lastSeenAt ? formatDateTimeText(item.lastSeenAt) : "未出现" }}</span>
                      <span v-else-if="col.key === 'policyRevision'" class="codeBadge">
                        {{ item.policy.revision === "0" ? "-" : `v${item.policy.revision}` }}
                      </span>
                      <div v-else-if="col.key === 'groupStatus'" class="stackedCell" :title="billingGroupStatus(asRecord(item)).title">
                        <div>
                          <span :class="['statusBadge', billingGroupStatus(asRecord(item)).tone]">{{ billingGroupStatus(asRecord(item)).label }}</span>
                        </div>
                        <span v-if="billingGroupStatus(asRecord(item)).detail" class="mutedText catalogErrorText">{{ billingGroupStatus(asRecord(item)).detail }}</span>
                      </div>
                    </td>
                    <td>
                      <div class="tableActionButtons">
                        <button type="button" :disabled="saving" @click.stop="openPolicyModal(item)">策略</button>
                        <button
                          v-if="upstreamTenant === 'coda'"
                          type="button"
                          :disabled="saving"
                          @click.stop="selectRowForSection('groups', asRecord(item))"
                        >
                          编辑
                        </button>
                      </div>
                    </td>
                  </tr>
                </tbody>
              </table>
            </div>
          </section>
        </template>

        <section v-else class="panelCard adminMainPane" aria-labelledby="sectionMainHeading">
          <header class="panelHeader">
            <div>
              <h2 id="sectionMainHeading" tabindex="-1">{{ currentSectionMeta.label }}</h2>
            </div>
            <div class="buttonRow">
              <template v-if="activeSection === 'models'">
                <label class="modelSearchFilter">
                  <span>搜索模型</span>
                  <input
                    v-model.trim="modelSearchQuery"
                    type="search"
                    placeholder="模型名称或 ID"
                    :disabled="loading"
                  />
                </label>
                <label class="modelGroupFilter">
                  <span>按分组筛选</span>
                  <select v-model="modelGroupFilter" :disabled="loading">
                    <option value="">全部分组（{{ tableRows.length }}）</option>
                    <option v-if="unassignedModelCount > 0" value="__unassigned__">未分配分组（{{ unassignedModelCount }}）</option>
                    <option v-for="group in modelGroupOptions" :key="group.id" :value="group.id">
                      {{ group.label }} {{ group.ratio === null ? '倍率待确认' : `×${group.ratio}` }}（{{ group.count }}）
                    </option>
                  </select>
                </label>
              </template>
              <button
                v-if="supportsCreateNew"
                type="button"
                class="inkButton"
                :disabled="loading || saving"
                @click="startCreateNew"
              >
                新建{{ currentSectionMeta.shortLabel }}
              </button>
            </div>
          </header>

          <form v-if="isPaginatedSection" class="filterBar" @submit.prevent="applyFilters">
            <div v-if="hasFilterControls" class="filterControls">
              <label v-if="activeSection === 'users'">
                <span>站点筛选</span>
                <select v-model="filterTenant" :disabled="loading || saving">
                  <option value="">全部站点</option>
                  <option v-for="item in allTenantOptions" :key="item.id" :value="item.id">{{ item.label }}</option>
                </select>
              </label>
              <label v-if="activeSection === 'orders' || activeSection === 'usage' || activeSection === 'ledger'">
                <span>用户 UUID</span>
                <input v-model.trim="filterUserId" :disabled="loading || saving" />
              </label>
              <label v-if="activeSection === 'orders'">
                <span>订单状态</span>
                <input v-model.trim="filterState" :disabled="loading || saving" />
              </label>
              <label v-if="activeSection === 'usage'">
                <span>调用状态</span>
                <select v-model="filterState" :disabled="loading || saving">
                  <option value="">全部</option>
                  <option value="running">running</option>
                  <option value="succeeded">succeeded</option>
                  <option value="failed">failed</option>
                  <option value="cancelled">cancelled</option>
                  <option value="unknown">unknown</option>
                </select>
              </label>
              <label v-if="activeSection === 'payNotifications'">
                <span>订单号（32位十六进制）</span>
                <input v-model.trim="filterOrderId" :disabled="loading || saving" />
              </label>
              <div class="buttonRow filterActions">
                <button type="submit" :disabled="loading || saving">筛选</button>
                <button type="button" class="ghostButton" :disabled="loading || saving" @click="resetFilters">重置</button>
              </div>
            </div>
            <div class="paginationBar">
              <span class="pageStatus">第 {{ Math.floor(pageOffset / pageLimit) + 1 }} 页 · 每页 {{ pageLimit }} 条</span>
              <div class="buttonRow">
                <button type="button" class="ghostButton" :disabled="loading || saving || pageOffset === 0" @click="changePage(-1)">上一页</button>
                <button type="button" class="ghostButton" :disabled="loading || saving || tableRows.length < pageLimit" @click="changePage(1)">下一页</button>
              </div>
            </div>
          </form>

          <div class="tableWrap">
            <table :class="['adminTable', { usageAdminTable: activeSection === 'usage' }]">
              <thead>
                <tr>
                  <th v-for="col in currentColumns" :key="col.key" scope="col">{{ col.label }}</th>
                  <th v-if="hasActionColumn" scope="col">操作</th>
                </tr>
              </thead>
              <tbody>
                <tr v-if="loading && visibleRows.length === 0">
                  <td :colspan="currentColumns.length + (hasActionColumn ? 1 : 0)" class="emptyCell">正在加载数据…</td>
                </tr>
                <tr v-else-if="visibleRows.length === 0">
                  <td :colspan="currentColumns.length + (hasActionColumn ? 1 : 0)" class="emptyCell">暂无记录</td>
                </tr>
                <tr
                  v-for="row in visibleRows"
                  :key="rowKey(row)"
                  :class="{
                    editableRow: isEditableListSection || activeSection === 'usage',
                    selectedRow: selectedRowKey !== null && selectedRowKey === rowKey(row),
                  }"
                  :tabindex="activeSection === 'usage' ? 0 : undefined"
                  :title="isResolvableUsage(row) ? '结果未知且不在自动对账中，可查看详情或人工处置' : (activeSection === 'usage' ? '点击查看日志详情' : undefined)"
                  @click="handleRowClick(row)"
                  @keydown.enter.self="handleRowClick(row)"
                >
                  <td v-for="col in currentColumns" :key="col.key">
                    <usageTableCell
                      v-if="activeSection === 'usage'"
                      :row="asUsageRow(row)"
                      :columnKey="col.key"
                      @resolve="openUsageResolveModal(row)"
                    />
                    <div v-else-if="col.key === 'modelPricing'" class="stackedCell" :title="formatCell(row, 'upstreamPricingSummary')">
                      <span>{{ formatCell(row, "rateSummary") }}</span>
                      <span class="mutedText">{{ formatGroupRatio(row) }}</span>
                    </div>
                    <span
                      v-else-if="col.key === 'modelAvailability'"
                      :class="['statusBadge', modelAvailability(row).tone]"
                      :title="modelAvailability(row).title"
                    >
                      {{ modelAvailability(row).label }}
                    </span>
                    <switchField
                      v-else-if="col.key === 'modelEnabled'"
                      class="tableSwitch"
                      :label="`启用 ${row.label}`"
                      :modelValue="row.enabled === true"
                      :disabled="loading || saving"
                      @click.stop
                      @update:modelValue="toggleModelEnabled(row, $event)"
                    />
                    <switchField
                      v-else-if="col.key === 'siteGroupVisible'"
                      class="tableSwitch"
                      :label="`向用户显示 ${row.groupId}`"
                      :modelValue="row.hidden !== true"
                      :disabled="loading || saving"
                      @click.stop
                      @update:modelValue="toggleSiteGroupVisible(row, $event)"
                    />
                    <div v-else-if="col.key === 'channelCatalogSummary'" class="stackedCell" :title="formatChannelCatalogTooltip(row)">
                      <span>{{ formatChannelCatalogCounts(row) }}</span>
                      <span class="mutedText">{{ formatChannelCatalogTime(row) }}</span>
                    </div>
                    <div v-else-if="col.key === 'channelCatalogStatus'" class="stackedCell" :title="channelCatalogBadge(row).title">
                      <div>
                        <span :class="['statusBadge', channelCatalogBadge(row).tone]">{{ channelCatalogBadge(row).label }}</span>
                      </div>
                      <span v-if="channelCatalogBadge(row).error" class="mutedText catalogErrorText">{{ channelCatalogBadge(row).error }}</span>
                    </div>
                    <div v-else-if="col.key === 'assignmentSummary'" class="stackedCell" :title="formatGroupAssignmentDetail(row)">
                      <span>{{ formatCell(row, "assignmentSummary") }}</span>
                      <span class="mutedText">{{ formatGroupAssignmentDetail(row) }}</span>
                    </div>
                    <div v-else-if="col.key === 'groupStatus'" class="stackedCell" :title="billingGroupStatus(row).title">
                      <div>
                        <span :class="['statusBadge', billingGroupStatus(row).tone]">{{ billingGroupStatus(row).label }}</span>
                      </div>
                      <span v-if="billingGroupStatus(row).detail" class="mutedText catalogErrorText">{{ billingGroupStatus(row).detail }}</span>
                    </div>
                    <span v-else :class="col.mono ? 'codeBadge' : undefined" :title="col.key === 'label' && row.modelId ? String(row.modelId) : undefined">
                      {{ formatCell(row, col.key) }}
                    </span>
                  </td>
                  <td v-if="hasActionColumn">
                    <div class="tableActionButtons">
                      <button type="button" :disabled="saving" @click.stop="selectRowForEdit(row)">编辑</button>
                      <button
                        v-if="activeSection === 'channels'"
                        type="button"
                        :disabled="saving || Boolean(syncingChannelId)"
                        :aria-busy="syncingChannelId === String(row.id)"
                        @click.stop="refreshChannelCatalog(row)"
                      >
                        刷新目录
                      </button>
                    </div>
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
        </section>
      </main>
    </div>

    <div
      v-if="editorModalOpen && !isReadOnlySection"
      class="dialogScrim"
      role="dialog"
      aria-modal="true"
      aria-labelledby="editorHeading"
      @click.self="closeEditorModal"
      @keydown="handleEditorDialogKeydown"
    >
      <div ref="editorDialogRef" class="dialogSurface editorDialogSurface" tabindex="-1">
        <header class="dialogHeader">
          <span class="dialogBadge" :data-tone="groupDeleteConfirming ? 'danger' : selectedRowKey || isSingletonEditor ? undefined : 'brand'" aria-hidden="true">
            <svg v-if="groupDeleteConfirming" width="24" height="24" viewBox="0 0 24 24" fill="none">
              <path d="M4 7h16M10 11v6M14 11v6M5 7l1 12a2 2 0 0 0 2 2h8a2 2 0 0 0 2 -2l1 -12M9 7V4a1 1 0 0 1 1 -1h4a1 1 0 0 1 1 1v3" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
            <svg v-else width="24" height="24" viewBox="0 0 24 24" fill="none">
              <path d="M4 20h4l10.5 -10.5a2.828 2.828 0 1 0 -4 -4l-10.5 10.5v4" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              <path d="M13.5 6.5l4 4" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
          </span>
          <h3 id="editorHeading">{{ editorHeadingText }}</h3>
          <p v-if="editorSubtext" class="dialogSubtitle">{{ editorSubtext }}</p>
          <button type="button" class="iconCloseButton" :disabled="saving" aria-label="关闭编辑窗口" @click="closeEditorModal">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
          </button>
        </header>

        <form v-if="editorSection === 'users' && isRoot" @submit.prevent="submitSave">
          <label>
            <span>用户 ID</span>
            <input :value="String(formState.userId ?? '')" disabled />
          </label>
          <label>
            <span>所属站点</span>
            <input :value="tenantName(formState.tenant)" disabled />
          </label>
          <label>
            <span>显示名称</span>
            <input v-model.trim="formState.displayName" required maxlength="64" :disabled="saving || formState.originalRole === 'root'" />
          </label>
          <label>
            <span>账号状态</span>
            <select v-model="formState.status" :disabled="saving || formState.originalRole === 'root'">
              <option value="active">正常</option>
              <option value="disabled">已停用</option>
            </select>
          </label>
          <label>
            <span>系统角色</span>
            <select v-model="formState.role" :disabled="saving || formState.tenant !== 'coda' || formState.originalRole === 'root'">
              <option value="user">普通用户</option>
              <option value="admin">管理员</option>
              <option v-if="formState.originalRole === 'root'" value="root">总管理员</option>
            </select>
          </label>
          <template v-if="formState.tenant === 'coda'">
            <label v-if="formState.originalRole !== 'root'">
              <span>重置密码</span>
              <input
                v-model="formState.password"
                type="password"
                dir="ltr"
                autocomplete="new-password"
                minlength="8"
                maxlength="128"
                placeholder="留空保持不变"
                :disabled="saving"
              />
            </label>
            <label>
              <span>积分调账（当前余额：{{ formState.balance ?? "0" }}）</span>
              <input
                v-model.trim="formState.adjustDelta"
                :required="Boolean(formState.adjustNote)"
                pattern="^-?(?:0|[1-9][0-9]{0,12})(?:\.[0-9]{1,6})?$"
                placeholder="留空不调账，正数增加，负数扣减"
                :disabled="saving"
                @input="refreshAdjustRequestId"
              />
            </label>
            <label>
              <span>调账备注</span>
              <input
                v-model.trim="formState.adjustNote"
                :required="Boolean(formState.adjustDelta)"
                maxlength="256"
                placeholder="填写积分变动时必填"
                :disabled="saving"
                @input="refreshAdjustRequestId"
              />
            </label>
          </template>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button
              type="submit"
              class="inkButton"
              :disabled="saving || (formState.originalRole === 'root' && !formState.adjustDelta)"
              :aria-busy="saving"
            >
              保存
            </button>
          </div>
        </form>
        <p v-else-if="editorSection === 'users'" class="mutedText">仅总管理员可修改用户</p>

        <form v-else-if="editorSection === 'points'" @submit.prevent="submitSave">
          <label>
            <span>每元兑换积分</span>
            <input v-model.trim="formState.pointsPerYuan" required pattern="^[0-9]{1,19}$" :disabled="saving" />
          </label>
          <label>
            <span>注册赠送积分</span>
            <input v-model.trim="formState.registerGift" required pattern="^[0-9]{1,16}$" :disabled="saving" />
          </label>
          <label>
            <span>积分有效天数</span>
            <input v-model.trim="formState.expiryDays" placeholder="留空为永久有效" pattern="^[0-9]{1,4}$" :disabled="saving" />
          </label>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'packages'" @submit.prevent="submitSave">
          <label v-if="formState.id">
            <span>套餐 ID</span>
            <input :value="String(formState.id)" disabled />
          </label>
          <label>
            <span>套餐名称</span>
            <input v-model.trim="formState.name" required maxlength="64" :disabled="saving" />
          </label>
          <label>
            <span>价格（分）</span>
            <input v-model.trim="formState.amountCents" required pattern="^[0-9]{1,14}$" :disabled="saving" />
          </label>
          <label>
            <span>基础积分</span>
            <input v-model.trim="formState.points" required pattern="^[0-9]{1,19}$" :disabled="saving" />
          </label>
          <label>
            <span>赠送积分</span>
            <input v-model.trim="formState.bonusPoints" required pattern="^[0-9]{1,19}$" :disabled="saving" />
          </label>
          <label>
            <span>排序权重</span>
            <input v-model.number="formState.sortOrder" type="number" min="-100000" max="100000" required :disabled="saving" />
          </label>
          <switchField v-model="formState.enabled" label="启用套餐" :disabled="saving" />
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'models'" @submit.prevent="submitSave">
          <label>
            <span>模型 ID</span>
            <input :value="formState.modelId" readonly />
          </label>
          <label>
            <span>显示名称</span>
            <input v-model.trim="formState.label" required maxlength="128" :disabled="saving" />
          </label>
          <label>
            <span>媒体类型</span>
            <select v-model="formState.mediaType" :disabled="saving || formState.billingMode === 'tokens'">
              <option value="text">文本</option>
              <option value="image">图像</option>
              <option value="video">视频</option>
              <option value="audio">语音</option>
              <option value="music">音乐</option>
            </select>
          </label>
          <label>
            <span>默认最大输出 Token</span>
            <input v-model.number="formState.defaultMaxTokens" type="number" min="1" max="1048576" required :disabled="saving" />
          </label>
          <label v-if="formState.mediaType === 'text'">
            <span>
              首选协议
              <template v-if="formState.supportedProtocols?.length">
                （上游声明：{{ formState.supportedProtocols.map((item: string) => protocolLabels[item] ?? item).join("、") }}）
              </template>
            </span>
            <select v-model="formState.preferredProtocol" :disabled="saving">
              <option value="auto">自动</option>
              <option value="openai-responses">{{ protocolLabels["openai-responses"] }}</option>
              <option value="openai-completions">{{ protocolLabels["openai-completions"] }}</option>
            </select>
          </label>
          <label>
            <span>能力规格（JSON）</span>
            <textarea v-model="formState.specsJson" rows="5" :disabled="saving" />
          </label>
          <switchField v-model="formState.enabled" label="启用模型" :disabled="saving" />
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'channels'" @submit.prevent="submitSave">
          <label v-if="formState.id">
            <span>渠道 ID</span>
            <input :value="String(formState.id)" disabled />
          </label>
          <label>
            <span>渠道名称</span>
            <input v-model.trim="formState.name" required maxlength="64" :disabled="saving" />
          </label>
          <label>
            <span>上游地址</span>
            <input v-model.trim="formState.baseUrl" required maxlength="512" :disabled="saving" />
          </label>
          <label>
            <span>
              访问令牌
              <template v-if="formState.id && !isChannelBaseUrlChanged && formState.accessTokenLast4 && formState.accessTokenLast4 !== 'invalid'">
                （末尾：{{ formState.accessTokenLast4 }}，留空不变）
              </template>
            </span>
            <input
              v-model="formState.accessToken"
              type="password"
              autocomplete="new-password"
              :required="isChannelAccessTokenRequired"
              :disabled="saving"
            />
          </label>
          <label>
            <span>媒体下载白名单（每行一个 Origin）</span>
            <textarea v-model="formState.downloadOriginsText" rows="3" :disabled="saving" />
          </label>
          <switchField v-model="formState.enabled" label="启用渠道" :disabled="saving" />
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'groups' && groupDeleteConfirming" @submit.prevent="submitGroupDelete">
          <div v-if="groupDeleteError" class="errorBanner" role="alert">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
              <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
            <span>{{ groupDeleteError }}</span>
          </div>
          <p class="dialogMessage">
            确定删除分组「{{ formState.originalLabel }}」？用户将不能再选择该分组，尚未发出的请求会被拒绝并退回预扣。以它为主分组的模型，不带分组后缀的模型 ID 将永久失效，用户须改选该模型的其他分组；没有其他分组的模型将不可用。删除后无法恢复。
          </p>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="cancelGroupDelete">返回</button>
            <button type="submit" class="dangerButton" :disabled="saving" :aria-busy="saving">
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M2.5 4.5H13.5M6 4.5V3C6 2.45 6.45 2 7 2H9C9.55 2 10 2.45 10 3V4.5M4 4.5L4.6 12.6C4.65 13.38 5.3 14 6.09 14H9.91C10.7 14 11.35 13.38 11.4 12.6L12 4.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
              <span>确认删除</span>
            </button>
          </div>
        </form>

        <form v-else-if="editorSection === 'groups'" @submit.prevent="submitSave">
          <label>
            <span>分组 ID</span>
            <input :value="String(formState.id ?? '')" disabled />
          </label>
          <label>
            <span>分组名称</span>
            <input v-model.trim="formState.label" required maxlength="64" :disabled="saving" />
          </label>
          <label>
            <span>计费倍率</span>
            <input v-model.trim="formState.ratio" type="number" step="any" min="0" max="1000" required :disabled="saving" />
          </label>
          <label>
            <span>倍率折扣（基点）</span>
            <input
              v-model.trim="formState.discountBps"
              inputmode="numeric"
              pattern="^[0-9]{1,5}$"
              required
              aria-describedby="groupDiscountHint"
              :disabled="saving"
            />
            <span id="groupDiscountHint" class="mutedText">{{ groupDiscountHint }}</span>
          </label>
          <label>
            <span>来源渠道</span>
            <select v-model="formState.sourceChannelId" required :disabled="saving" @change="handleGroupSourceChange">
              <option value="" disabled>选择上游渠道</option>
              <option
                v-if="formState.sourceChannelId && !channelMap.has(String(formState.sourceChannelId))"
                :value="formState.sourceChannelId"
                disabled
              >
                {{ formState.sourceChannelName || formState.sourceChannelId }}（渠道已不存在，请重新选择）
              </option>
              <option
                v-for="ch in channelOptions"
                :key="ch.id"
                :value="ch.id"
                :disabled="!ch.enabled && ch.id !== formState.sourceChannelId"
              >
                {{ ch.name }}{{ !ch.enabled ? " · 已停用" : "" }}{{ !ch.catalog || ch.catalog.syncStatus === "idle" ? " · 目录待同步" : "" }}{{ ch.catalog?.syncStatus === "error" || ch.catalog?.syncStatus === "sourceInvalid" ? " · 目录异常" : "" }}
              </option>
            </select>
          </label>
          <label>
            <span>上游分组</span>
            <select
              v-model="formState.upstreamGroupId"
              required
              :disabled="saving || !formState.sourceChannelId || (selectedChannelCatalogGroups.length === 0 && !formState.upstreamGroupId)"
            >
              <option value="" disabled>
                {{ !formState.sourceChannelId ? "请先选择上游渠道" : selectedChannelCatalogGroups.length === 0 ? "该渠道暂无已同步分组" : "选择上游分组" }}
              </option>
              <option
                v-if="formState.upstreamGroupId && !selectedChannelHasCurrentUpstreamGroup"
                :value="formState.upstreamGroupId"
                disabled
              >
                {{ formState.upstreamGroupId }}（映射已失效：渠道目录中不存在该分组）
              </option>
              <option
                v-for="ug in selectedChannelCatalogGroups"
                :key="ug.id"
                :value="ug.id"
                :disabled="isUpstreamGroupOptionDisabled(ug)"
              >
                {{ formatUpstreamGroupOptionLabel(ug) }}
              </option>
            </select>
          </label>
          <div v-if="groupFormChannelNotice" class="infoBanner" role="status">
            <span>{{ groupFormChannelNotice }}</span>
          </div>
          <div v-if="groupFormMappingWarning" class="errorBanner" role="alert">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
              <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
            <span>{{ groupFormMappingWarning }}</span>
          </div>
          <div v-if="groupFormStatusWarning" class="errorBanner" role="alert">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
              <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
            <span>{{ groupFormStatusWarning }}</span>
          </div>
          <div class="buttonRow">
            <button v-if="selectedRowKey" type="button" class="dangerButton" :disabled="saving" @click="startGroupDelete">
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M2.5 4.5H13.5M6 4.5V3C6 2.45 6.45 2 7 2H9C9.55 2 10 2.45 10 3V4.5M4 4.5L4.6 12.6C4.65 13.38 5.3 14 6.09 14H9.91C10.7 14 11.35 13.38 11.4 12.6L12 4.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
              <span>删除分组</span>
            </button>
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button
              type="submit"
              class="inkButton"
              :disabled="saving || Boolean(groupFormMappingWarning) || Boolean(groupFormLabelConflictText)"
              :aria-busy="saving"
            >
              保存
            </button>
          </div>
        </form>

        <form v-else-if="editorSection === 'mail'" @submit.prevent="submitSave">
          <label>
            <span>Resend 接口地址</span>
            <input v-model.trim="formState.apiBaseUrl" required maxlength="256" :disabled="saving" />
          </label>
          <label>
            <span>发件人地址</span>
            <input v-model.trim="formState.from" required maxlength="256" :disabled="saving" />
          </label>
          <label>
            <span>
              API Key
              <template v-if="formState.apiKeyLast4">（末尾：{{ formState.apiKeyLast4 }}，留空不变）</template>
            </span>
            <input v-model="formState.apiKey" type="password" autocomplete="new-password" :required="!formState.configured" :disabled="saving" />
          </label>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'turnstile'" @submit.prevent="submitSave">
          <switchField v-model="formState.enabled" label="启用人机验证" :disabled="saving" />
          <label>
            <span>当前生效供应商</span>
            <select v-model="formState.provider" :disabled="saving">
              <option value="turnstile">Cloudflare Turnstile</option>
              <option value="cap">Cap（自托管验证）</option>
            </select>
          </label>
          <label>
            <span>Turnstile Site Key</span>
            <input v-model.trim="formState.siteKey" maxlength="256" :required="Boolean(formState.enabled) && formState.provider === 'turnstile'" :disabled="saving" />
          </label>
          <label>
            <span>
              Turnstile Secret Key
              <template v-if="formState.secretConfigured">（已配置，留空不变）</template>
            </span>
            <input v-model="formState.secretKey" type="password" autocomplete="new-password" :disabled="saving" />
          </label>
          <label>
            <span>Cap 服务地址（HTTPS 根地址）</span>
            <input v-model.trim="formState.capOrigin" maxlength="256" :required="Boolean(formState.enabled) && formState.provider === 'cap'" :disabled="saving" />
          </label>
          <label>
            <span>Cap 登录（含关联账号）Site Key</span>
            <input v-model.trim="formState.capLoginSiteKey" maxlength="128" :required="Boolean(formState.enabled) && formState.provider === 'cap'" :disabled="saving" />
          </label>
          <label>
            <span>
              Cap 登录 Secret Key
              <template v-if="formState.capLoginSecretConfigured">（已配置，留空不变）</template>
            </span>
            <input v-model="formState.capLoginSecretKey" type="password" autocomplete="new-password" :disabled="saving" />
          </label>
          <label>
            <span>Cap 注册（含注册发码）Site Key</span>
            <input v-model.trim="formState.capRegisterSiteKey" maxlength="128" :required="Boolean(formState.enabled) && formState.provider === 'cap'" :disabled="saving" />
          </label>
          <label>
            <span>
              Cap 注册 Secret Key
              <template v-if="formState.capRegisterSecretConfigured">（已配置，留空不变）</template>
            </span>
            <input v-model="formState.capRegisterSecretKey" type="password" autocomplete="new-password" :disabled="saving" />
          </label>
          <label>
            <span>Cap 重置密码 Site Key</span>
            <input v-model.trim="formState.capResetSiteKey" maxlength="128" :required="Boolean(formState.enabled) && formState.provider === 'cap'" :disabled="saving" />
          </label>
          <label>
            <span>
              Cap 重置密码 Secret Key
              <template v-if="formState.capResetSecretConfigured">（已配置，留空不变）</template>
            </span>
            <input v-model="formState.capResetSecretKey" type="password" autocomplete="new-password" :disabled="saving" />
          </label>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'registration'" @submit.prevent="submitSave">
          <switchField v-model="formState.enabled" label="允许公开自助注册" :disabled="saving" />
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'relay'" @submit.prevent="submitSave">
          <label>
            <span>接力链路</span>
            <select v-model="formState.mode" :disabled="saving">
              <option value="server">服务器原生链路</option>
              <option value="worker">Cloudflare Workers 链路</option>
            </select>
          </label>
          <label>
            <span>Worker 地址</span>
            <input v-model.trim="formState.workerOrigin" maxlength="256" placeholder="https://relay.example.com" :required="formState.mode === 'worker'" :disabled="saving" />
          </label>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'payment'" @submit.prevent="submitSave">
          <p class="dialogMessage">易支付协议网关。同时启用官方接口时，支付宝与微信支付优先走官方接口。</p>
          <switchField v-model="formState.enabled" label="启用 EZpay 收款" :disabled="saving" />
          <label>
            <span>EZpay 网关地址</span>
            <input v-model.trim="formState.gatewayOrigin" required maxlength="256" :disabled="saving" />
          </label>
          <label>
            <span>商户号（PID）</span>
            <input v-model.trim="formState.pid" required pattern="^[0-9]{1,32}$" :disabled="saving" />
          </label>
          <label>
            <span>
              商户密钥
              <template v-if="formState.keyLast4">（末尾：{{ formState.keyLast4 }}，留空不变）</template>
            </span>
            <input v-model="formState.merchantKey" type="password" autocomplete="new-password" :required="!formState.configured" :disabled="saving" />
          </label>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'rechargeOptions'" @submit.prevent="submitSave">
          <p class="dialogMessage">按元计价，到账积分 = 金额 × 积分规则中的每元兑换积分。与套餐同价的快捷金额不重复显示。</p>
          <label>
            <span>快捷金额（元，空格或逗号分隔，最多 12 个）</span>
            <input v-model="formState.presetYuanText" inputmode="numeric" placeholder="例如 10 30 50 100" :disabled="saving" />
          </label>
          <switchField v-model="formState.customEnabled" label="允许自定义金额" :disabled="saving" />
          <div class="inlineRow">
            <label>
              <span>自定义下限（元）</span>
              <input v-model.trim="formState.customMinYuan" inputmode="numeric" required pattern="^[0-9]{1,8}$" :disabled="saving" />
            </label>
            <label>
              <span>自定义上限（元）</span>
              <input v-model.trim="formState.customMaxYuan" inputmode="numeric" required pattern="^[0-9]{1,8}$" :disabled="saving" />
            </label>
          </div>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'payAlipay'" @submit.prevent="submitSave">
          <p class="dialogMessage">支付宝开放平台「电脑网站支付」，RSA2 公钥模式。异步通知地址：<span class="codeBadge">{{ formState.notifyUrl }}</span></p>
          <switchField v-model="formState.enabled" label="启用支付宝官方接口" :disabled="saving" />
          <switchField v-model="formState.sandbox" label="使用沙箱环境" :disabled="saving" />
          <label>
            <span>APPID</span>
            <input v-model.trim="formState.appId" required inputmode="numeric" pattern="^[0-9]{16}$" autocomplete="off" :disabled="saving" />
          </label>
          <label>
            <span>应用私钥{{ formState.configured ? "（留空不变）" : "" }}</span>
            <textarea v-model="formState.privateKey" rows="3" autocomplete="off" spellcheck="false" placeholder="PKCS#8 或 PKCS#1，PEM 或去掉头尾的 Base64" :required="!formState.configured" :disabled="saving" />
          </label>
          <label>
            <span>支付宝公钥{{ formState.configured ? "（留空不变）" : "" }}</span>
            <textarea v-model="formState.alipayPublicKey" rows="3" autocomplete="off" spellcheck="false" placeholder="开放平台「支付宝公钥」，不是应用公钥" :required="!formState.configured" :disabled="saving" />
          </label>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'payWechat'" @submit.prevent="submitSave">
          <p class="dialogMessage">微信支付 APIv3「Native 支付」，用户扫码付款；支持微信支付公钥或平台证书验签。回调地址：<span class="codeBadge">{{ formState.notifyUrl }}</span></p>
          <switchField v-model="formState.enabled" label="启用微信支付官方接口" :disabled="saving" />
          <div class="inlineRow">
            <label>
              <span>商户号</span>
              <input v-model.trim="formState.mchId" required inputmode="numeric" pattern="^[0-9]{8,12}$" autocomplete="off" :disabled="saving" />
            </label>
            <label>
              <span>AppID</span>
              <input v-model.trim="formState.appId" required pattern="^wx[0-9a-f]{16}$" autocomplete="off" :disabled="saving" />
            </label>
          </div>
          <label>
            <span>商户 API 证书序列号</span>
            <input v-model.trim="formState.serialNo" required pattern="^[0-9A-Fa-f]{8,64}$" autocomplete="off" :disabled="saving" />
          </label>
          <label>
            <span>商户 API 私钥（apiclient_key.pem）{{ formState.configured ? "，留空不变" : "" }}</span>
            <textarea v-model="formState.privateKey" rows="3" autocomplete="off" spellcheck="false" :required="!formState.configured" :disabled="saving" />
          </label>
          <label>
            <span>APIv3 密钥{{ formState.apiV3KeyLast4 ? `（末尾 ${formState.apiV3KeyLast4}，留空不变）` : "" }}</span>
            <input v-model="formState.apiV3Key" type="password" maxlength="32" autocomplete="new-password" :required="!formState.configured" :disabled="saving" />
          </label>
          <label>
            <span>微信支付公钥 ID 或平台证书序列号</span>
            <input v-model.trim="formState.publicKeyId" required placeholder="PUB_KEY_ID_…" autocomplete="off" :disabled="saving" />
          </label>
          <label>
            <span>微信支付公钥或平台证书{{ formState.configured ? "（留空不变）" : "" }}</span>
            <textarea v-model="formState.publicKey" rows="3" autocomplete="off" spellcheck="false" :required="!formState.configured" :disabled="saving" />
          </label>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'payStripe'" @submit.prevent="submitSave">
          <p class="dialogMessage">Stripe Checkout 托管收银台，按人民币收款。在 Stripe 后台为以下地址添加 Webhook，事件选 checkout.session.completed 与 checkout.session.async_payment_succeeded：<span class="codeBadge">{{ formState.notifyUrl }}</span></p>
          <switchField v-model="formState.enabled" label="启用 Stripe 收款" :disabled="saving" />
          <label>
            <span>Secret Key{{ formState.secretKeyLast4 ? `（末尾 ${formState.secretKeyLast4}，留空不变）` : "" }}</span>
            <input v-model="formState.secretKey" type="password" autocomplete="new-password" placeholder="sk_live_… 或 rk_live_…" :required="!formState.configured" :disabled="saving" />
          </label>
          <label>
            <span>Webhook 签名密钥{{ formState.webhookSecretLast4 ? `（末尾 ${formState.webhookSecretLast4}，留空不变）` : "" }}</span>
            <input v-model="formState.webhookSecret" type="password" autocomplete="new-password" placeholder="whsec_…" :required="!formState.configured" :disabled="saving" />
          </label>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>

        <form v-else-if="editorSection === 'clients'" @submit.prevent="submitSave">
          <label>
            <span>客户端 ID</span>
            <select v-model="formState.clientId" :disabled="saving || Boolean(selectedRowKey)" @change="handleClientIdPresetChange">
              <option value="codaWorkbench">codaWorkbench</option>
              <option value="codaDesktop">codaDesktop</option>
              <option value="newApiSiteA">newApiSiteA</option>
              <option value="newApiSiteB">newApiSiteB</option>
            </select>
          </label>
          <label>
            <span>显示名称</span>
            <input v-model.trim="formState.name" required maxlength="64" :disabled="saving" />
          </label>
          <label>
            <span>授权回调地址（每行一个）</span>
            <textarea
              v-model="formState.redirectUrisText"
              rows="3"
              required
              :disabled="saving || formState.clientId === 'codaDesktop'"
            />
          </label>
          <label>
            <span>登出回调地址（每行一个）</span>
            <textarea v-model="formState.postLogoutRedirectUrisText" rows="3" :disabled="saving" />
          </label>
          <switchField v-model="formState.enabled" label="启用客户端" :disabled="saving" />
          <switchField
            v-if="formState.clientId !== 'codaDesktop'"
            v-model="formState.rotateSecret"
            label="轮换客户端密钥"
            :disabled="saving"
          />
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeEditorModal">取消</button>
            <button type="submit" class="inkButton" :disabled="saving" :aria-busy="saving">保存</button>
          </div>
        </form>
      </div>
    </div>

    <div
      v-if="usageResolveModalOpen && usageResolveTarget"
      class="dialogScrim"
      role="dialog"
      aria-modal="true"
      aria-labelledby="usageResolveHeading"
      @click.self="closeUsageResolveModal"
      @keydown="handleUsageResolveKeydown"
    >
      <div ref="usageResolveDialogRef" class="dialogSurface editorDialogSurface" tabindex="-1">
        <header class="dialogHeader">
          <span class="dialogBadge" data-tone="danger" aria-hidden="true">
            <svg width="24" height="24" viewBox="0 0 24 24" fill="none">
              <path d="M12 9v4" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              <path d="M10.363 3.591l-8.106 13.534a1.914 1.914 0 0 0 1.636 2.871h16.214a1.914 1.914 0 0 0 1.636 -2.87l-8.106 -13.536a1.914 1.914 0 0 0 -3.274 0z" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              <path d="M12 16h.01" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
          </span>
          <h3 id="usageResolveHeading">人工处置未知用量</h3>
          <button type="button" class="iconCloseButton" :disabled="saving" aria-label="关闭处置窗口" @click="closeUsageResolveModal">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
          </button>
        </header>

        <div v-if="usageResolveError" class="errorBanner" role="alert">
          <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
            <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
          <span>{{ usageResolveError }}</span>
        </div>

        <dl class="usageResolveSummary">
          <dt>模型</dt>
          <dd>{{ usageResolveTarget.modelId }}</dd>
          <dt>用户 ID</dt>
          <dd>{{ usageResolveTarget.userId }}</dd>
          <dt>未知原因</dt>
          <dd>{{ usageResolveTarget.reconcileReason ?? "-" }}</dd>
          <dt>请求 ID</dt>
          <dd>{{ usageResolveTarget.requestId }}</dd>
        </dl>

        <form :aria-busy="saving" @submit.prevent="submitUsageResolve">
          <fieldset :disabled="saving">
            <legend class="usageResolveLegend">处置方式</legend>
            <label v-for="item in usageResolveChoices" :key="item.value" class="usageResolveChoice">
              <input v-model="usageResolveDecision" type="radio" name="usageResolveDecision" :value="item.value" />
              <span>{{ item.label }}</span>
            </label>
          </fieldset>

          <label>
            <span>处置备注</span>
            <textarea v-model.trim="usageResolveNote" required maxlength="200" rows="3" :disabled="saving" />
          </label>
          <div class="buttonRow">
            <button type="button" class="ghostButton" :disabled="saving" @click="closeUsageResolveModal">取消</button>
            <button type="submit" class="dangerButton" :disabled="saving || !usageResolveNote" :aria-busy="saving">
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M8 1.5L14.5 13H1.5L8 1.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                <path d="M8 6V9.2M8 11.2H8.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
              确认处置
            </button>
          </div>
        </form>
      </div>
    </div>

    <usageDetailModal
      :item="usageDetail"
      @close="closeUsageDetail"
      @resolve="openResolveFromDetail"
    />

    <modelRegistrationReminder
      :models="listedPendingModels"
      :hiddenCount="confirmedGenericCount"
      :open="modelReminderOpen"
      @close="closeModelReminder(false)"
      @acknowledge="closeModelReminder(true)"
    />

    <capabilityDriftDialog
      :drifts="capabilityDrifts"
      :open="driftDialogOpen"
      @close="closeDriftDialog(false)"
      @manual="closeDriftDialog(true)"
      @synced="refreshPendingModels"
    />

    <groupPolicyModal
      :open="policyModalOpen"
      :groupItem="policyModalTarget"
      :createTenant="policyCreateTenant"
      :saving="saving"
      :errorText="policyModalError"
      @close="closePolicyModal"
      @save="submitPolicySave"
    />

    <div
      v-if="issuedSecretModal"
      class="dialogScrim"
      role="dialog"
      aria-modal="true"
      aria-labelledby="secretDialogTitle"
      @keydown="handleDialogKeydown"
    >
      <div ref="secretDialogRef" class="dialogSurface" tabindex="-1">
        <header class="dialogHeader">
          <span class="dialogBadge" data-tone="success" aria-hidden="true">
            <svg width="24" height="24" viewBox="0 0 24 24" fill="none">
              <path d="M16.555 3.843l3.602 3.602a2.877 2.877 0 0 1 0 4.069l-2.643 2.643a2.877 2.877 0 0 1 -4.069 0l-.301 -.301l-6.558 6.558a2 2 0 0 1 -1.239 .578l-.175 .008h-1.172a1 1 0 0 1 -.993 -.883l-.007 -.117v-1.172a2 2 0 0 1 .467 -1.284l.119 -.13l.414 -.414h2v-2h2v-2l2.144 -2.144l-.301 -.301a2.877 2.877 0 0 1 0 -4.069l2.643 -2.643a2.877 2.877 0 0 1 4.069 0z" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              <path d="M15 9h.01" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
          </span>
          <h3 id="secretDialogTitle">客户端密钥已签发（仅显示一次）</h3>
          <button type="button" class="iconCloseButton" aria-label="关闭对话框" @click="closeSecretModal">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
          </button>
        </header>
        <p class="dialogMessage">
          客户端 <strong>{{ issuedSecretModal.clientId }}</strong> 的新密钥如下。服务端仅存储单向哈希，关闭窗口后将无法再次查看：
        </p>
        <div class="codeBadge">{{ issuedSecretModal.secret }}</div>
        <div class="buttonRow">
          <button type="button" class="inkButton" @click="closeSecretModal">我已安全保存</button>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, reactive, ref, watch } from "vue";
import { preferredEndpoints, tenantLabels, type EndpointType } from "@coda/identity/types";
import { ssoAdminApi } from "./adminApi";
import type {
  SsoAdminApiSection,
  SsoAdminCatalogGroup,
  SsoAdminChannelCatalogSummary,
  SsoAdminChannelItem,
  SsoAdminClientId,
  SsoAdminGroupPolicyRow,
  SsoAdminGroupPolicySaveInput,
  SsoAdminLocalGroupOption,
  SsoAdminPricingSyncSummary,
  SsoAdminSection,
  SsoAdminSiteLoginMode,
  SsoAdminSiteSettingsView,
  SsoAdminTokenPriceRates,
  SsoAdminTokenRates,
  SsoAdminTenantId,
  SsoAdminPendingModel,
  SsoAdminCapabilityDrift,
  SsoAdminUsageItem,
  SsoAdminUsageRate,
} from "./adminApi";
import {
  adminMergedSections,
  modelsRouteTenant,
  navigate,
  setNavigationBlocked as setRouterNavigationBlocked,
  upstreamRouteTenant,
} from "./router";
import switchField from "./switchField.vue";
import usageDetailModal from "./usageDetailModal.vue";
import modelRegistrationReminder from "./modelRegistrationReminder.vue";
import capabilityDriftDialog from "./capabilityDriftDialog.vue";
import groupPolicyModal from "./groupPolicyModal.vue";
import siteModelsPanel from "./siteModelsPanel.vue";
import { formatDateTime, formatUsageRates } from "./usageFormat";
import telemetryPanel from "./telemetryPanel.vue";
import { formatBpsDiscount, formatBpsPercent } from "./discountFormat";
import usageTableCell from "./usageTableCell.vue";
import { focusFirstAction, trapDialogKeydown, useAutoClear } from "./dialogFocus";

const props = defineProps<{
  section: SsoAdminSection;
  actorRole: "user" | "admin" | "root";
}>();

const emit = defineEmits<{
  close: [];
}>();

type SectionMeta = {
  id: SsoAdminSection;
  label: string;
  shortLabel: string;
};

type ColumnDef = {
  key: string;
  label: string;
  mono?: boolean;
};

const sectionMetaMap: Record<SsoAdminSection, SectionMeta> = {
  users: { id: "users", label: "用户与权限", shortLabel: "用户" },
  points: { id: "points", label: "积分规则", shortLabel: "积分" },
  packages: { id: "packages", label: "充值套餐", shortLabel: "套餐" },
  models: { id: "models", label: "模型定价管理", shortLabel: "模型" },
  siteModels: { id: "siteModels", label: "站点模型能力声明", shortLabel: "模型声明" },
  upstreams: { id: "upstreams", label: "上游与分组", shortLabel: "分组" },
  channels: { id: "channels", label: "上游模型渠道", shortLabel: "渠道" },
  groups: { id: "groups", label: "分组定价管理", shortLabel: "分组" },
  groupPolicies: { id: "groupPolicies", label: "分组路由策略", shortLabel: "策略" },
  siteSettings: { id: "siteSettings", label: "站点运行参数", shortLabel: "站点参数" },
  siteAGroups: { id: "siteAGroups", label: `${tenantLabels.siteA} 分组显示`, shortLabel: "分组显示" },
  siteGroups: { id: "siteGroups", label: `${tenantLabels.siteB} 分组显示`, shortLabel: "分组显示" },
  mail: { id: "mail", label: "邮件服务", shortLabel: "邮件" },
  turnstile: { id: "turnstile", label: "人机验证", shortLabel: "人机验证" },
  registration: { id: "registration", label: "公开注册开关", shortLabel: "注册" },
  relay: { id: "relay", label: "跨端接力链路", shortLabel: "接力" },
  payment: { id: "payment", label: "EZpay 易支付", shortLabel: "EZpay" },
  rechargeOptions: { id: "rechargeOptions", label: "充值金额选项", shortLabel: "充值选项" },
  payAlipay: { id: "payAlipay", label: "支付宝官方接口", shortLabel: "支付宝" },
  payWechat: { id: "payWechat", label: "微信支付官方接口", shortLabel: "微信支付" },
  payStripe: { id: "payStripe", label: "Stripe 官方接口", shortLabel: "Stripe" },
  clients: { id: "clients", label: "OIDC 客户端", shortLabel: "客户端" },
  orders: { id: "orders", label: "充值订单流水", shortLabel: "订单" },
  usage: { id: "usage", label: "模型调用计量", shortLabel: "用量" },
  ledger: { id: "ledger", label: "钱包积分账本", shortLabel: "账本" },
  audit: { id: "audit", label: "管理操作审计", shortLabel: "审计" },
  payNotifications: { id: "payNotifications", label: "支付回调日志", shortLabel: "回调" },
  telemetry: { id: "telemetry", label: "使用统计", shortLabel: "统计" },
};

// 合并了单项配置的页面在导航中使用页面名，页内各卡片仍用分区名。
const pageLabels: Partial<Record<SsoAdminSection, string>> = {
  models: "模型与能力",
  packages: "计费与充值",
  clients: "认证与接入",
};

function navItem(id: SsoAdminSection) {
  return { id, label: pageLabels[id] ?? sectionMetaMap[id].label };
}

const navGroups: { title: string; items: { id: SsoAdminSection; label: string }[] }[] = [
  {
    title: "运营数据",
    items: [navItem("telemetry")],
  },
  {
    title: "基础设置",
    items: [navItem("users"), navItem("packages"), navItem("clients")],
  },
  {
    title: "模型与渠道",
    items: [navItem("upstreams"), navItem("models")],
  },
  {
    title: "审计与流水",
    items: [navItem("orders"), navItem("usage"), navItem("ledger"), navItem("audit"), navItem("payNotifications")],
  },
];

const singletonSections: SsoAdminSection[] = ["points", "mail", "turnstile", "registration", "relay", "payment", "rechargeOptions", "payAlipay", "payWechat", "payStripe"];

const siteGroupSectionTenant: Partial<Record<SsoAdminSection, "siteA" | "siteB">> = {
  siteAGroups: "siteA",
  siteGroups: "siteB",
};

function isApiSection(section: SsoAdminSection): section is SsoAdminApiSection {
  return section !== "upstreams" && section !== "siteAGroups" && section !== "telemetry";
}

const upstreamTenantTabs: { id: SsoAdminTenantId; label: string }[] = [
  { id: "coda", label: "Coda 渠道" },
  { id: "siteA", label: tenantLabels.siteA },
  { id: "siteB", label: tenantLabels.siteB },
];

const allTenantOptions: { id: SsoAdminTenantId; label: string }[] = [
  { id: "coda", label: tenantLabels.coda },
  { id: "siteA", label: tenantLabels.siteA },
  { id: "siteB", label: tenantLabels.siteB },
];

const activeSection = ref<SsoAdminSection>(props.section);
const mobileNav = window.matchMedia("(max-width: 760px)");
const navOpen = ref(!mobileNav.matches);
const contentRef = ref<HTMLElement>();
const telemetryPanelRef = ref<InstanceType<typeof telemetryPanel>>();
const siteModelsPanelRef = ref<InstanceType<typeof siteModelsPanel>>();
const siteModelsBusy = ref(false);
const siteModelsDialogOpen = ref(false);
const modelTenant = ref<SsoAdminTenantId>(modelsRouteTenant.value);
const loading = ref(false);
let sectionLoadRevision = 0;
const saving = ref(false);
const errorMessage = ref("");
const noticeMessage = ref("");
useAutoClear(errorMessage, "");
useAutoClear(noticeMessage, "");

const pageLimit = ref(50);
const pageOffset = ref(0);
const filterTenant = ref<"" | SsoAdminTenantId>("");
const filterUserId = ref("");
const filterOrderId = ref("");
const filterState = ref("");

const tableRows = ref<Record<string, unknown>[]>([]);
const groupPolicyRows = ref<SsoAdminGroupPolicyRow[]>([]);
const upstreamTenant = ref<SsoAdminTenantId>(upstreamRouteTenant.value);
const upstreamGroupSearch = ref("");
const currentSiteSettings = ref<SsoAdminSiteSettingsView | null>(null);
const currentSiteLoginMode = ref<SsoAdminSiteLoginMode>("password");
const siteSettingsDraftDeclaredOnly = ref(false);
const savingSiteSettings = ref(false);
const policyModalOpen = ref(false);
const policyModalTarget = ref<SsoAdminGroupPolicyRow | null>(null);
const policyCreateTenant = ref<SsoAdminTenantId | null>(null);
const policyModalError = ref("");
useAutoClear(policyModalError, "");
let lastPolicyTrigger: HTMLElement | null = null;
const modelGroupFilter = ref("");
const modelSearchQuery = ref("");
const localBillingGroups = ref<SsoAdminLocalGroupOption[]>([]);
const localGroupsMap = computed(() => new Map(localBillingGroups.value.map(g => [g.id, g])));

// 模型可同时属于多个本地分组；旧接口只返回主分组时退回 billingGroupId。
function rowGroups(row: Record<string, unknown>): { id: string; label: string; ratio: number | null }[] {
  if (Array.isArray(row.billingGroups)) {
    return (row.billingGroups as { id: string; label: string; ratio: number | null }[])
      .map(group => ({ ...group, id: group.id.toLowerCase() }));
  }
  const id = typeof row.billingGroupId === "string" && row.billingGroupId ? row.billingGroupId.toLowerCase() : "";
  if (!id) return [];
  const label = typeof row.billingGroupLabel === "string" && row.billingGroupLabel ? row.billingGroupLabel : id;
  return [{ id, label, ratio: typeof row.billingGroupRatio === "number" ? row.billingGroupRatio : null }];
}

const unassignedModelCount = computed(() => {
  if (activeSection.value !== "models") return 0;
  return tableRows.value.filter(row => !rowGroups(row).length).length;
});

const modelGroupOptions = computed(() => {
  if (activeSection.value !== "models") return [];
  const counts = new Map<string, number>();
  const metaMap = new Map<string, { label: string; ratio: number | null }>();
  for (const g of localBillingGroups.value) {
    const id = g.id.toLowerCase();
    metaMap.set(id, { label: g.label || id, ratio: g.ratio });
    counts.set(id, 0);
  }
  for (const row of tableRows.value) {
    for (const group of rowGroups(row)) {
      counts.set(group.id, (counts.get(group.id) ?? 0) + 1);
      if (!metaMap.has(group.id)) metaMap.set(group.id, { label: group.label, ratio: group.ratio });
    }
  }
  return [...counts.entries()]
    .map(([id, count]) => {
      const meta = metaMap.get(id) ?? { label: id, ratio: null };
      return { id, count, label: meta.label, ratio: meta.ratio };
    })
    .sort((left, right) => left.label.localeCompare(right.label));
});

const visibleRows = computed(() => {
  if (activeSection.value !== "models") return tableRows.value;
  const groupFilter = modelGroupFilter.value;
  const query = modelSearchQuery.value.trim().toLowerCase();
  return tableRows.value.filter(row => {
    if (groupFilter === "__unassigned__") {
      if (rowGroups(row).length) return false;
    } else if (groupFilter) {
      if (!rowGroups(row).some(group => group.id === groupFilter)) return false;
    }
    if (query) {
      const label = String(row.label ?? "").toLowerCase();
      const modelId = String(row.modelId ?? "").toLowerCase();
      if (!label.includes(query) && !modelId.includes(query)) return false;
    }
    return true;
  });
});

watch([modelGroupOptions, unassignedModelCount], ([options, unassigned]) => {
  if (!modelGroupFilter.value) return;
  if (modelGroupFilter.value === "__unassigned__") {
    if (unassigned === 0) modelGroupFilter.value = "";
    return;
  }
  if (!options.some(group => group.id === modelGroupFilter.value)) {
    modelGroupFilter.value = "";
  }
});

const auxData = ref<Partial<Record<SsoAdminSection, Record<string, unknown>>>>({});
const editorSection = ref<SsoAdminSection>(props.section);
const selectedRowKey = ref<string | null>(null);

const formState = reactive<Record<string, any>>({});

const issuedSecretModal = ref<{ clientId: string; secret: string } | null>(null);
const secretDialogRef = ref<HTMLElement>();
const editorModalOpen = ref(false);
// 分组编辑弹窗内的删除二次确认视图；失败提示显示在确认视图内，背景层此时不可访问。
const groupDeleteConfirming = ref(false);
const groupDeleteError = ref("");
useAutoClear(groupDeleteError, "");
const editorDialogRef = ref<HTMLElement>();
const syncingChannelId = ref("");
const pricingSyncState = ref<SsoAdminPricingSyncSummary | null>(null);
const savedPricingSourceBaseline = ref<{
  sourceChannelId: string;
  pointsPerUsd: string;
} | null>(null);
const pricingSourceDraftInitialized = ref(false);
const channelOptions = ref<SsoAdminChannelItem[]>([]);
const channelMap = computed(() => new Map(channelOptions.value.map(ch => [ch.id.toLowerCase(), ch])));
const pricingSourceChannelInput = ref("");
const pricingSourceRateInput = ref("1");
const syncingPricingSource = ref(false);
const usageResolveModalOpen = ref(false);
const usageResolveTarget = ref<SsoAdminUsageItem | null>(null);
const usageResolveDecision = ref<"release" | "charge">("release");
const usageResolveNote = ref("");
const usageResolveLabels = { release: "释放预扣（退回积分）", charge: "按预扣扣费" } as const;
const usageResolveChoices = computed(() => (usageResolveTarget.value?.resolveDecisions ?? []).map(value => ({ value, label: usageResolveLabels[value] })));
const usageResolveError = ref("");
useAutoClear(usageResolveError, "");
const usageResolveDialogRef = ref<HTMLElement>();
let lastUsageResolveTrigger: HTMLElement | null = null;
const usageDetail = ref<SsoAdminUsageItem | null>(null);
let lastUsageDetailTrigger: HTMLElement | null = null;
let lastFocusedElement: HTMLElement | null = null;
let lastEditorTrigger: HTMLElement | null = null;

// 能力声明未显式登记的模型（全部类型）：打开后台、刷新与每次手动同步后重新读取，出现未确认过的模型时弹窗提醒。
// 必须登记的（视频适配器、音乐能力）一直列出并在模型价格页计数；使用通用声明的在「知道了」后不再列出。
const pendingModels = ref<SsoAdminPendingModel[]>([]);
// 上游能力变化：确认记录按 `<键>|<上游值>` 记在本浏览器，上游再变时重新弹窗；「稍后提醒」只在本次打开后台期间生效。
const capabilityDrifts = ref<SsoAdminCapabilityDrift[]>([]);
const driftDialogOpen = ref(false);
const driftAckKey = "codaSsoAdminDriftAck";
const driftSeen = new Set<string>();
const driftSignature = (drift: SsoAdminCapabilityDrift) => `${drift.key}|${drift.upstream.join(",")}`;
const modelReminderOpen = ref(false);
const modelReminderAckKey = "codaSsoAdminModelAck";
// 本页已关闭过提醒的模型（「稍后提醒」只在本次打开后台期间生效）。
const modelReminderSeen = new Set<string>();

// 「知道了」的模型记在本浏览器；存储不可用时按未确认处理，最多多提醒一次。
function readModelReminderAck(): Set<string> {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(modelReminderAckKey) ?? "[]");
    return new Set(Array.isArray(raw) ? raw.filter((id): id is string => typeof id === "string") : []);
  } catch {
    return new Set();
  }
}

const modelReminderAck = ref(readModelReminderAck());
const listedPendingModels = computed(() =>
  pendingModels.value.filter(item => item.gap !== "genericSpecs" || !modelReminderAck.value.has(item.key)));
const requiredPendingCount = computed(() => pendingModels.value.filter(item => item.gap !== "genericSpecs").length);
const reviewPendingCount = computed(() => listedPendingModels.value.length - requiredPendingCount.value);
const confirmedGenericCount = computed(() => pendingModels.value.length - listedPendingModels.value.length);

const anyDialogOpen = computed(() =>
  editorModalOpen.value ||
  policyModalOpen.value ||
  siteModelsDialogOpen.value ||
  usageResolveModalOpen.value ||
  Boolean(usageDetail.value) ||
  Boolean(issuedSecretModal.value) ||
  (modelReminderOpen.value && listedPendingModels.value.length > 0) ||
  (driftDialogOpen.value && capabilityDrifts.value.length > 0),
);

async function refreshPendingModels() {
  let items: SsoAdminPendingModel[];
  let drifts: SsoAdminCapabilityDrift[];
  try {
    ({ items, drifts } = await ssoAdminApi.pendingModels());
  } catch {
    // ACT: 提醒只是辅助信息，读取失败不打断后台操作，保留上次结果，下次刷新或同步后再读。
    return;
  }
  pendingModels.value = items;
  capabilityDrifts.value = drifts ?? [];
  if (!capabilityDrifts.value.length && driftDialogOpen.value) closeDriftDialog(false);
  if (!listedPendingModels.value.length) {
    if (modelReminderOpen.value) closeModelReminder(false);
  } else {
    maybeOpenModelReminder();
  }
  maybeOpenDriftDialog();
}

// 打开前记下焦点，关闭后还给原来的按钮；原元素已不在页面时落到页面标题。
let modelReminderReturnFocus: HTMLElement | null = null;

function openModelReminder() {
  modelReminderReturnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  modelReminderOpen.value = true;
}

// 有未确认（没选过「知道了」、本页也没关过）的模型，且没有其他弹窗时自动弹出。
function maybeOpenModelReminder() {
  if (anyDialogOpen.value) return;
  if (listedPendingModels.value.some(item => !modelReminderAck.value.has(item.key) && !modelReminderSeen.has(item.key))) {
    openModelReminder();
  }
}

function closeModelReminder(acknowledge: boolean) {
  const ids = listedPendingModels.value.map(item => item.key);
  for (const id of ids) modelReminderSeen.add(id);
  if (acknowledge) {
    // 只保留仍待处理的确认记录，已登记的模型移出，避免存储无限增长。
    const pendingIds = new Set(pendingModels.value.map(item => item.key));
    const next = new Set([...modelReminderAck.value].filter(id => pendingIds.has(id)));
    for (const id of ids) next.add(id);
    modelReminderAck.value = next;
    try {
      localStorage.setItem(modelReminderAckKey, JSON.stringify([...next]));
    } catch {
      // 存储不可用时只在本次打开期间不再弹出。
    }
  }
  modelReminderOpen.value = false;
  const target = modelReminderReturnFocus;
  modelReminderReturnFocus = null;
  // 等背景解除 inert 后再还焦点。
  void nextTick(() => {
    if (target?.isConnected && target !== document.body) target.focus();
    else focusPageHeading();
  });
}

function readDriftAck(): Set<string> {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(driftAckKey) ?? "[]");
    return new Set(Array.isArray(raw) ? raw.filter((id): id is string => typeof id === "string") : []);
  } catch {
    return new Set();
  }
}

let driftReturnFocus: HTMLElement | null = null;

function openDriftDialog() {
  driftReturnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  driftDialogOpen.value = true;
}

// 有本页没看过、也没选过「手动同步」的变化，且没有其他弹窗时自动弹出。
function maybeOpenDriftDialog() {
  if (anyDialogOpen.value) return;
  const acked = readDriftAck();
  if (capabilityDrifts.value.some(drift => !acked.has(driftSignature(drift)) && !driftSeen.has(driftSignature(drift)))) {
    openDriftDialog();
  }
}

function closeDriftDialog(manual: boolean) {
  const signatures = capabilityDrifts.value.map(driftSignature);
  for (const signature of signatures) driftSeen.add(signature);
  if (manual) {
    // 只保留仍存在的变化记录，避免存储无限增长。
    const current = new Set(signatures);
    const next = [...readDriftAck()].filter(signature => current.has(signature));
    try {
      localStorage.setItem(driftAckKey, JSON.stringify([...new Set([...next, ...signatures])]));
    } catch {
      // 存储不可用时只在本次打开期间不再弹出。
    }
  }
  driftDialogOpen.value = false;
  const target = driftReturnFocus;
  driftReturnFocus = null;
  void nextTick(() => {
    if (target?.isConnected && target !== document.body) target.focus();
    else focusPageHeading();
  });
}

// 自动提醒被其他弹窗挡住时，其他弹窗关闭后补弹（提醒自身关闭时模型已记为看过，不会重复弹出）。
// 待登记提醒优先，关闭后再弹能力变化。
watch(anyDialogOpen, open => {
  if (!open) maybeOpenModelReminder();
  if (!anyDialogOpen.value) maybeOpenDriftDialog();
});

const currentSectionMeta = computed(() => sectionMetaMap[activeSection.value]);
const pageLabel = computed(() => navItem(activeSection.value).label);
const auxSections = computed(() => adminMergedSections[activeSection.value] ?? []);
const isSingletonEditor = computed(() => singletonSections.includes(editorSection.value));

const isReadOnlySection = computed(() =>
  ["orders", "usage", "ledger", "audit", "payNotifications"].includes(activeSection.value),
);

const isPaginatedSection = computed(() =>
  ["users", "orders", "usage", "ledger", "audit", "payNotifications"].includes(activeSection.value),
);

const isRoot = computed(() => props.actorRole === "root");

const isEditableListSection = computed(() =>
  ["users", "packages", "models", "channels", "groups", "clients"].includes(activeSection.value) &&
  (activeSection.value !== "users" || isRoot.value),
);

const hasActionColumn = computed(() => isEditableListSection.value);

const supportsCreateNew = computed(() =>
  ["packages", "channels", "groups", "clients"].includes(activeSection.value),
);

const hasFilterControls = computed(() =>
  ["users", "orders", "usage", "ledger", "payNotifications"].includes(activeSection.value),
);

const isChannelBaseUrlChanged = computed(() =>
  Boolean(formState.id) &&
  String(formState.baseUrl ?? "").trim() !== String(formState.originalBaseUrl ?? "").trim(),
);

const isChannelAccessTokenRequired = computed(() =>
  !formState.id ||
  isChannelBaseUrlChanged.value ||
  !formState.accessTokenLast4 ||
  formState.accessTokenLast4 === "invalid",
);

const selectedGroupChannel = computed(() => {
  const cid = String(formState.sourceChannelId ?? "").trim().toLowerCase();
  return cid ? channelMap.value.get(cid) ?? null : null;
});

const selectedChannelCatalogGroups = computed<SsoAdminCatalogGroup[]>(() => {
  const groups = selectedGroupChannel.value?.catalog?.groups;
  return Array.isArray(groups) ? groups : [];
});

const selectedChannelHasCurrentUpstreamGroup = computed(() => {
  const gid = String(formState.upstreamGroupId ?? "").trim();
  if (!gid) return true;
  return selectedChannelCatalogGroups.value.some(ug => ug.id === gid);
});

function isUpstreamGroupOptionDisabled(ug: SsoAdminCatalogGroup): boolean {
  return Boolean(ug.subscriptionOnly || ug.autoRouting);
}

function formatUpstreamGroupOptionLabel(ug: SsoAdminCatalogGroup): string {
  const title = ug.label && ug.label !== ug.id ? `${ug.id}（${ug.label}）` : ug.id;
  const ratioText = typeof ug.ratio === "number" ? ` · 上游参考 ×${ug.ratio}` : "";
  const countText = Array.isArray(ug.modelIds) ? ` · ${ug.modelIds.length} 个模型` : "";
  const tagText = ug.subscriptionOnly
    ? " · 订阅专属（不可选）"
    : ug.autoRouting
      ? " · 自动路由（不可选）"
      : "";
  return `${title}${ratioText}${countText}${tagText}`;
}

function findUpstreamCatalogGroup(sourceChannelId: string, upstreamGroupId: string): SsoAdminCatalogGroup | null {
  if (!sourceChannelId || !upstreamGroupId) return null;
  const ch = channelMap.value.get(sourceChannelId.toLowerCase());
  const groups = ch?.catalog?.groups;
  if (!Array.isArray(groups)) return null;
  return groups.find(g => g.id === upstreamGroupId) ?? null;
}

const groupFormChannelNotice = computed(() => {
  if (editorSection.value !== "groups") return "";
  const ch = selectedGroupChannel.value;
  if (!ch) return "";
  const catalog = ch.catalog;
  if (!catalog || catalog.syncStatus === "idle") {
    return "所选渠道目录尚未完成首次同步，可在上方「上游模型渠道」点击「刷新目录」。";
  }
  if (catalog.syncStatus === "stale") {
    return `所选渠道最近一次刷新异常，当前使用已缓存的目录快照${catalog.lastError ? `（${catalog.lastError}）` : ""}。`;
  }
  return "";
});

const groupFormMappingWarning = computed(() => {
  if (editorSection.value !== "groups") return "";
  const cid = String(formState.sourceChannelId ?? "").trim().toLowerCase();
  const gid = String(formState.upstreamGroupId ?? "").trim();
  if (!cid) return "";
  const ch = channelMap.value.get(cid);
  if (!ch) {
    return "当前绑定的上游渠道已不存在，请重新选择有效的上游渠道。";
  }
  if (!ch.enabled) {
    return "所选上游渠道处于停用状态，请先启用该渠道或切换其他上游渠道。";
  }
  const catalog = ch.catalog;
  if (catalog?.syncStatus === "sourceInvalid") {
    return catalog.lastError || "所选上游渠道访问令牌已失效，无法绑定其分组。";
  }
  if (catalog?.syncStatus === "error" && selectedChannelCatalogGroups.value.length === 0) {
    return catalog.lastError || "所选上游渠道目录同步失败，暂无可选分组。";
  }
  if (!gid) return "";
  if (selectedChannelCatalogGroups.value.length > 0 && !selectedChannelHasCurrentUpstreamGroup.value) {
    return `当前绑定的上游分组「${gid}」在该渠道目录中不存在（映射已失效），请重新选择。`;
  }
  const matched = selectedChannelCatalogGroups.value.find(ug => ug.id === gid);
  if (matched && (matched.subscriptionOnly || matched.autoRouting)) {
    return `所选上游分组「${gid}」为订阅专属或自动路由分组，不能作为固定计费分组。`;
  }
  return "";
});

// 分组之间允许包含相同模型，唯一约束是名称不重复（不区分大小写，与服务端一致）。
const groupFormLabelConflictText = computed(() => {
  if (editorSection.value !== "groups") return "";
  const label = String(formState.label ?? "").trim().toLowerCase();
  const currentId = String(formState.id ?? "").trim().toLowerCase();
  if (!label) return "";
  const sourceRows = activeSection.value === "upstreams"
    ? groupPolicyRows.value.map(item => asRecord(item))
    : tableRows.value;
  const same = sourceRows.find(row =>
    String(row.id ?? "").toLowerCase() !== currentId && String(row.label ?? "").trim().toLowerCase() === label);
  return same ? `分组名称「${String(same.label)}」已存在，请换一个名称。` : "";
});

const groupFormStatusWarning = computed(() => {
  if (editorSection.value !== "groups") return "";
  if (groupFormLabelConflictText.value) return groupFormLabelConflictText.value;
  const savedError = typeof formState.syncError === "string" && formState.syncError ? formState.syncError : "";
  const unchangedBinding =
    String(formState.sourceChannelId ?? "").toLowerCase() === String(formState.originalSourceChannelId ?? "").toLowerCase() &&
    String(formState.upstreamGroupId ?? "") === String(formState.originalUpstreamGroupId ?? "");
  return unchangedBinding ? savedError : "";
});

// 仅用于后台展示折后倍率；实际计费由服务端按 BigInt 定点换算。
function discountedRatio(ratio: number, bps: number): number {
  return Number((ratio * bps / 10000).toFixed(6));
}

const groupDiscountHint = computed(() => {
  const bps = Number(String(formState.discountBps ?? "").trim());
  if (!Number.isInteger(bps) || bps < 1 || bps > 10000) return "填写 1–10000 的整数，10000 为原价";
  if (bps === 10000) return "10000 = 原价，不打折";
  const ratio = Number(String(formState.ratio ?? "").trim());
  const after = Number.isFinite(ratio) && ratio > 0 ? `，实付倍率 ×${discountedRatio(ratio, bps)}` : "";
  return `${bps} = ${formatBpsDiscount(bps)}（${formatBpsPercent(bps)}）${after}`;
});

const hasUnsavedPricingSourceChanges = computed(() => {
  const baseline = savedPricingSourceBaseline.value;
  if (!baseline) return false;
  return (
    pricingSourceChannelInput.value.trim() !== baseline.sourceChannelId ||
    pricingSourceRateInput.value.trim() !== baseline.pointsPerUsd
  );
});

const pricingSyncStatusLabel = computed(() => {
  const s = pricingSyncState.value?.syncStatus;
  if (!s || s === "disabled") return "未绑定（无 Coda Bot 模型）";
  if (s === "syncing" || s === "idle") return "正在同步";
  if (s === "succeeded" || s === "synced") return "已自动同步";
  if (s === "partial" || s === "stale") return "部分同步";
  if (s === "failed" || s === "error") return "同步失败（保留原价）";
  if (s === "sourceInvalid") return "来源渠道不可用";
  return s;
});

const pricingSyncStatusTone = computed(() => {
  const s = pricingSyncState.value?.syncStatus;
  if (s === "succeeded" || s === "synced") return "toneSuccess";
  if (s === "partial" || s === "stale") return "toneWarning";
  if (s === "syncing" || s === "idle") return "toneInfo";
  if (s === "failed" || s === "error" || s === "sourceInvalid") return "toneDanger";
  return "toneNeutral";
});

function setNavigationBlocked(blocked: boolean) {
  setRouterNavigationBlocked(blocked || hasUnsavedPricingSourceChanges.value || hasUnsavedSiteSettingsChanges.value);
}

watch(hasUnsavedPricingSourceChanges, () => {
  setNavigationBlocked(saving.value || Boolean(syncingChannelId.value) || syncingPricingSource.value || Boolean(issuedSecretModal.value));
}, { flush: "sync" });

const editorHeadingText = computed(() => {
  const meta = sectionMetaMap[editorSection.value];
  if (groupDeleteConfirming.value) return "删除分组";
  if (editorSection.value === "users") return "编辑用户";
  if (isSingletonEditor.value) return `配置${meta.label}`;
  return selectedRowKey.value ? `编辑${meta.shortLabel}` : `新建${meta.shortLabel}`;
});

const editorSubtext = computed(() => "");

const channelTableColumns: ColumnDef[] = [
  { key: "name", label: "渠道名称" },
  { key: "baseUrl", label: "上游地址", mono: true },
  { key: "isPricingSource", label: "定价来源" },
  { key: "accessTokenLast4", label: "访问令牌尾号", mono: true },
  { key: "channelCatalogSummary", label: "同步目录" },
  { key: "channelCatalogStatus", label: "目录状态" },
  { key: "enabled", label: "状态" },
];

const channelTableRows = computed(() =>
  channelOptions.value as unknown as Record<string, unknown>[]);

const upstreamGroupColumns = computed<ColumnDef[]>(() => {
  if (upstreamTenant.value === "coda") {
    return [
      { key: "codaGroupName", label: "分组" },
      { key: "groupRatio", label: "计费倍率", mono: true },
      { key: "assignmentSummary", label: "上游渠道与分组" },
      { key: "policyVisible", label: "可见" },
      { key: "policyEndpoints", label: "端点" },
      { key: "policyPreferred", label: "首选" },
      { key: "policyModelCount", label: "模型数", mono: true },
      { key: "groupStatus", label: "状态" },
    ];
  }
  return [
    { key: "groupKey", label: "分组", mono: true },
    { key: "siteRatio", label: "倍率", mono: true },
    { key: "siteCeiling", label: "站点上限" },
    { key: "policyVisible", label: "可见" },
    { key: "policyEndpoints", label: "端点" },
    { key: "policyPreferred", label: "首选" },
    { key: "policyModelCount", label: "模型数", mono: true },
    { key: "lastSeenAt", label: "最近出现" },
    { key: "policyRevision", label: "策略版本", mono: true },
  ];
});

const filteredGroupPolicyRows = computed(() => {
  const q = upstreamGroupSearch.value.trim().toLowerCase();
  if (!q) return groupPolicyRows.value;
  return groupPolicyRows.value.filter(item =>
    item.groupKey.toLowerCase().includes(q) || (item.label ?? "").toLowerCase().includes(q));
});

const endpointShortLabels: Readonly<Record<EndpointType, string>> = {
  openai: "Chat",
  "openai-response": "Responses",
  "openai-response-compact": "Compact",
  "openai-completion": "Completions",
  anthropic: "Messages",
  gemini: "Gemini",
  embeddings: "Embeddings",
  "gemini-embedding": "Gemini Emb",
  "jina-rerank": "Rerank",
  "image-generation": "生图",
  "image-edit": "改图",
  "audio-speech": "语音合成",
  "audio-transcription": "语音识别",
  "audio-translation": "语音翻译",
  "audio-generation": "音频生成",
  "openai-video": "OpenAI 视频",
  "video-generation": "视频生成",
  music: "音乐",
  moderation: "审核",
};

function asRecord(row: SsoAdminGroupPolicyRow): Record<string, unknown> {
  return row as unknown as Record<string, unknown>;
}

function formatSiteGroupRatio(item: SsoAdminGroupPolicyRow): string {
  if (item.subscriptionOnly) return "订阅";
  if (typeof item.ratio === "number" && Number.isFinite(item.ratio)) return `×${item.ratio}`;
  return "-";
}

function siteCeilingMeta(item: SsoAdminGroupPolicyRow): { label: string; tone: string } {
  switch (item.siteCeiling) {
    case "allowed": return { label: "允许", tone: "toneSuccess" };
    case "blocked": return { label: "站点未开放", tone: "toneWarning" };
    case "unrestricted": return { label: "未限制", tone: "toneNeutral" };
    default: return { label: "未知", tone: "toneNeutral" };
  }
}

function formatEndpointListShort(list: readonly EndpointType[], max = 3): string {
  if (!list.length) return "无";
  const shown = list.slice(0, max).map(ep => endpointShortLabels[ep] ?? ep);
  return list.length > max ? `${shown.join(" / ")} 等 ${list.length} 项` : shown.join(" / ");
}

function formatPolicyEndpointSummary(item: SsoAdminGroupPolicyRow): string {
  const p = item.policy;
  if (p.endpointMode === "inherit") return "继承上游";
  const modeLabel = p.endpointMode === "restrict" ? "旧版收窄" : "自定义";
  return `${modeLabel} · ${formatEndpointListShort(p.endpoints, 2)}`;
}

function formatPolicyEndpointSubtext(item: SsoAdminGroupPolicyRow): string {
  const upstream = item.upstreamEndpoints.endpoints;
  if (!upstream.length) return "";
  return `上游：${formatEndpointListShort(upstream, 3)}`;
}

function formatPolicyEndpointDetail(item: SsoAdminGroupPolicyRow): string {
  const p = item.policy;
  const policyPart = p.endpointMode === "inherit"
    ? "当前策略：继承上游声明"
    : `当前策略（${p.endpointMode === "restrict" ? "旧版收窄，重新保存后改为自定义" : "自定义"}）：${p.endpoints.map(ep => endpointShortLabels[ep] ?? ep).join("、")}`;
  const upstreamPart = item.upstreamEndpoints.endpoints.length
    ? `上游声明：${item.upstreamEndpoints.endpoints.map(ep => endpointShortLabels[ep] ?? ep).join("、")}`
    : "上游未显式声明端点";
  return `${policyPart} · ${upstreamPart}`;
}

function formatPolicyPreferred(item: SsoAdminGroupPolicyRow): string {
  const p = item.policy;
  if (p.preferredEndpoint) return endpointShortLabels[p.preferredEndpoint] ?? p.preferredEndpoint;
  const candidates = p.endpoints.filter(ep => (preferredEndpoints as readonly string[]).includes(ep));
  return candidates.length === 1 ? endpointShortLabels[candidates[0]!] ?? candidates[0]! : "自动";
}

const currentColumns = computed<ColumnDef[]>(() => {
  switch (activeSection.value) {
    case "users":
      return [
        { key: "username", label: "用户名" },
        { key: "displayName", label: "显示名称" },
        { key: "tenant", label: "站点", mono: true },
        { key: "role", label: "角色", mono: true },
        { key: "status", label: "状态", mono: true },
        { key: "balance", label: "积分余额", mono: true },
        { key: "totpEnabled", label: "双重验证" },
      ];
    case "packages":
      return [
        { key: "name", label: "名称" },
        { key: "amountCents", label: "金额(分)", mono: true },
        { key: "points", label: "基础积分", mono: true },
        { key: "bonusPoints", label: "赠送积分", mono: true },
        { key: "totalPoints", label: "总计积分", mono: true },
        { key: "sortOrder", label: "排序", mono: true },
        { key: "enabled", label: "状态" },
      ];
    case "models":
      return [
        { key: "label", label: "模型" },
        { key: "mediaType", label: "类型" },
        { key: "billingMode", label: "计费" },
        { key: "modelPricing", label: "基础单价 / 分组倍率" },
        { key: "modelAvailability", label: "可用状态" },
        { key: "modelEnabled", label: "启用" },
      ];
    case "channels":
      return [
        { key: "name", label: "渠道名称" },
        { key: "baseUrl", label: "上游地址", mono: true },
        { key: "isPricingSource", label: "定价来源" },
        { key: "accessTokenLast4", label: "访问令牌尾号", mono: true },
        { key: "channelCatalogSummary", label: "同步目录" },
        { key: "channelCatalogStatus", label: "目录状态" },
        { key: "enabled", label: "状态" },
      ];
    case "groups":
      return [
        { key: "label", label: "分组名称" },
        { key: "id", label: "分组 ID", mono: true },
        { key: "groupRatio", label: "计费倍率", mono: true },
        { key: "assignmentSummary", label: "上游渠道与分组" },
        { key: "modelCount", label: "覆盖模型数", mono: true },
        { key: "groupStatus", label: "状态与冲突" },
      ];
    case "siteAGroups":
    case "siteGroups":
      return [
        { key: "groupId", label: "分组 ID", mono: true },
        { key: "siteGroupVisible", label: "向用户显示" },
        { key: "lastSeenAt", label: "最近出现" },
      ];
    case "clients":
      return [
        { key: "clientId", label: "客户端 ID", mono: true },
        { key: "name", label: "名称" },
        { key: "clientType", label: "类型", mono: true },
        { key: "secretConfigured", label: "密钥状态" },
        { key: "redirectUris", label: "回调地址" },
        { key: "enabled", label: "状态" },
      ];
    case "orders":
      return [
        { key: "id", label: "订单号", mono: true },
        { key: "userId", label: "用户 ID", mono: true },
        { key: "amountCents", label: "金额(分)", mono: true },
        { key: "points", label: "积分", mono: true },
        { key: "provider", label: "收款渠道" },
        { key: "state", label: "状态", mono: true },
        { key: "channelTradeNo", label: "渠道单号", mono: true },
        { key: "createdAt", label: "创建时间" },
      ];
    case "usage":
      return [
        { key: "usageTime", label: "时间" },
        { key: "usageChannel", label: "渠道" },
        { key: "usageUser", label: "用户" },
        { key: "usageGroup", label: "分组" },
        { key: "usageModel", label: "模型" },
        { key: "usageStream", label: "流" },
        { key: "usageTokens", label: "Tokens" },
        { key: "usageCost", label: "费用" },
        { key: "usageLatency", label: "耗时" },
        { key: "usageSummary", label: "详情" },
      ];
    case "ledger":
      return [
        { key: "userId", label: "用户 ID", mono: true },
        { key: "type", label: "类型", mono: true },
        { key: "delta", label: "变动积分", mono: true },
        { key: "balanceAfter", label: "变动后余额", mono: true },
        { key: "note", label: "备注" },
        { key: "createdAt", label: "时间" },
      ];
    case "audit":
      return [
        { key: "targetType", label: "目标类型", mono: true },
        { key: "targetId", label: "目标标识", mono: true },
        { key: "actorId", label: "操作管理员", mono: true },
        { key: "afterSummary", label: "变更摘要" },
        { key: "ip", label: "来源 IP", mono: true },
        { key: "createdAt", label: "时间" },
      ];
    case "payNotifications":
      return [
        { key: "orderId", label: "订单号", mono: true },
        { key: "channelTradeNo", label: "渠道流水号", mono: true },
        { key: "verified", label: "验签结果" },
        { key: "outcome", label: "处理结果", mono: true },
        { key: "ip", label: "回调 IP", mono: true },
        { key: "createdAt", label: "时间" },
      ];
    default:
      return [];
  }
});

function summaryEntriesFor(section: SsoAdminSection, d: Record<string, unknown>): { label: string; value: string }[] {
  switch (section) {
    case "points":
      return [
        { label: "每元兑换积分", value: String(d.pointsPerYuan ?? "1") },
        { label: "注册赠送积分", value: String(d.registerGift ?? "0") },
        { label: "积分过期策略", value: d.expiryDays ? `${d.expiryDays} 天` : "永久有效" },
      ];
    case "mail":
      return [
        { label: "配置状态", value: d.configured ? "已配置" : "未配置" },
        { label: "服务商", value: String(d.provider ?? "resend") },
        { label: "接口地址", value: String(d.apiBaseUrl ?? "-") },
        { label: "发件人", value: String(d.from || "-") },
        { label: "API Key 尾号", value: d.apiKeyLast4 ? `****${d.apiKeyLast4}` : "未设置" },
      ];
    case "turnstile": {
      const cap = (d.cap ?? {}) as Record<string, unknown>;
      const capLogin = (cap.login ?? {}) as Record<string, unknown>;
      const capRegister = (cap.register ?? {}) as Record<string, unknown>;
      const capReset = (cap.resetPassword ?? {}) as Record<string, unknown>;
      const formatCapPurpose = (item: Record<string, unknown>) =>
        item.siteKey ? `${String(item.siteKey)}（${item.secretConfigured ? "密钥已存" : "缺密钥"}）` : "未设置";
      return [
        { label: "启用状态", value: d.enabled ? "已启用" : "未启用" },
        { label: "当前生效供应商", value: d.provider === "cap" ? "Cap（自托管验证）" : "Cloudflare Turnstile" },
        { label: "Turnstile Site Key", value: String(d.siteKey || "未设置") },
        { label: "Turnstile Secret", value: d.secretConfigured ? "已加密存储" : "未设置" },
        { label: "Cap 服务地址", value: String(cap.origin || "未设置") },
        { label: "Cap 登录密钥", value: formatCapPurpose(capLogin) },
        { label: "Cap 注册密钥", value: formatCapPurpose(capRegister) },
        { label: "Cap 重置密码密钥", value: formatCapPurpose(capReset) },
      ];
    }
    case "registration":
      return [
        { label: "公开自助注册", value: d.enabled ? "允许注册" : "已关闭注册" },
      ];
    case "relay":
      return [
        { label: "当前链路", value: d.mode === "worker" ? "Cloudflare Workers" : "服务器原生" },
        { label: "Worker 中继地址", value: String(d.workerOrigin || "未设置") },
      ];
    case "payment":
      return [
        { label: "收款状态", value: providerStateText(d) },
        { label: "网关地址", value: String(d.gatewayOrigin || "-") },
        { label: "商户号 PID", value: String(d.pid || "-") },
        { label: "商户密钥尾号", value: d.keyLast4 ? `****${d.keyLast4}` : "未设置" },
      ];
    case "rechargeOptions": {
      const presets = Array.isArray(d.presetYuan) ? (d.presetYuan as number[]) : [];
      return [
        { label: "快捷金额", value: presets.length ? presets.map(v => `¥${v}`).join("、") : "未设置" },
        { label: "自定义金额", value: d.customEnabled ? `¥${d.customMinYuan}–${d.customMaxYuan}` : "未开放" },
      ];
    }
    case "payAlipay":
      return [
        { label: "收款状态", value: providerStateText(d) },
        { label: "APPID", value: String(d.appId || "-") },
        { label: "环境", value: d.configured ? (d.sandbox ? "沙箱" : "正式") : "-" },
        { label: "异步通知地址", value: String(d.notifyUrl || "-") },
      ];
    case "payWechat":
      return [
        { label: "收款状态", value: providerStateText(d) },
        { label: "商户号", value: String(d.mchId || "-") },
        { label: "AppID", value: String(d.appId || "-") },
        { label: "回调地址", value: String(d.notifyUrl || "-") },
      ];
    case "payStripe":
      return [
        { label: "收款状态", value: providerStateText(d) },
        { label: "模式", value: d.configured ? (d.mode === "live" ? "正式（live）" : "测试（test）") : "-" },
        { label: "Secret Key 尾号", value: d.secretKeyLast4 ? `****${d.secretKeyLast4}` : "未设置" },
        { label: "Webhook 地址", value: String(d.notifyUrl || "-") },
      ];
    default:
      return [];
  }
}

function providerStateText(d: Record<string, unknown>): string {
  if (!d.configured) return "未配置";
  return d.enabled ? "已启用" : "已停用";
}

function generateUuid(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, b => b.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

function refreshAdjustRequestId() {
  formState.adjustRequestId = generateUuid();
}

function clearBanners() {
  errorMessage.value = "";
  noticeMessage.value = "";
}

function rowKey(row: Record<string, unknown>): string {
  return String(row.id ?? row.modelId ?? row.clientId ?? "");
}

function summarizeObject(obj: unknown): string {
  if (!obj || typeof obj !== "object") return "-";
  const entries = Object.entries(obj as Record<string, unknown>).slice(0, 4);
  if (entries.length === 0) return "-";
  return entries
    .map(([k, v]) => `${k}:${Array.isArray(v) ? `[${v.length}]` : String(v)}`)
    .join(", ");
}

function formatDateTimeText(raw: string | null | undefined): string {
  return raw ? formatDateTime(raw) : "从未";
}

// 上游基础单价，积分/1M Token（1 积分 = 1 美元），与 AITREEZ 定价页一致（未乘分组倍率）。
function formatUpstreamRates(rates: SsoAdminTokenPriceRates): string {
  const parts = [`输入 ${rates.input}`, `输出 ${rates.output}`];
  if (rates.cacheRead !== undefined) parts.push(`缓存读 ${rates.cacheRead}`);
  if (rates.cacheWrite !== undefined) parts.push(`缓存写 ${rates.cacheWrite}`);
  if (rates.cacheWrite1h !== undefined) parts.push(`缓存写1h ${rates.cacheWrite1h}`);
  return `${parts.join(" / ")} 积分/1M Token`;
}


const mediaTypeLabels: Record<string, string> = { text: "文本", image: "图像", video: "视频", audio: "语音", music: "音乐" };
const protocolLabels: Record<string, string> = { "openai-responses": "Responses", "openai-completions": "Chat Completions" };
const billingModeLabels: Record<string, string> = { tokens: "按 Token", perCall: "按次", perSecond: "按秒" };
const providerSectionIds: Record<string, SsoAdminSection> = { ezpay: "payment", alipay: "payAlipay", wechatPay: "payWechat", stripe: "payStripe" };
const payTypeLabels: Record<string, string> = { alipay: "支付宝", wxpay: "微信支付", stripe: "银行卡" };

function formatGroupRatio(row: Record<string, unknown>): string {
  const groups = rowGroups(row);
  const groupReason = typeof row.billingGroupReason === "string" && row.billingGroupReason ? row.billingGroupReason : "";
  if (!groups.length) {
    return groupReason || "本地分组：未分配分组";
  }
  const parts = groups.map(group => {
    const localMeta = localGroupsMap.value.get(group.id);
    const label = group.label || localMeta?.label || group.id;
    const ratio = group.ratio ?? (typeof localMeta?.ratio === "number" ? localMeta.ratio : null);
    return ratio !== null ? `${label} ×${ratio}` : label;
  });
  return `本地分组：${parts.join("、")}${groupReason ? `（${groupReason}）` : ""}`;
}

function modelAvailability(row: Record<string, unknown>): { label: string; tone: string; title?: string } {
  const syncReason = typeof row.pricingSyncReason === "string" && row.pricingSyncReason ? row.pricingSyncReason : "";
  const groupReason = typeof row.billingGroupReason === "string" && row.billingGroupReason ? row.billingGroupReason : "";
  const reason = [syncReason, groupReason].filter(Boolean).join("；") || undefined;
  if (row.enabled !== true) return { label: "已停用", tone: "toneNeutral", title: reason };
  if (row.pricingSyncStatus === "unsupported") return { label: "不支持计价", tone: "toneDanger", title: reason || "上游计费方式暂不支持" };
  if (row.pricingSyncStatus === "missing") return { label: "待同步价格", tone: "toneWarning", title: reason || "基础价格待同步或已下线" };
  if (!rowGroups(row).length) {
    return { label: "未分配分组", tone: "toneWarning", title: reason || "尚未被任何分组定价管理覆盖" };
  }
  const canRoute = typeof row.canRoute === "boolean"
    ? row.canRoute
    : row.hasEnabledChannel === true && !groupReason;
  if (!canRoute) {
    return { label: "分组不可用", tone: "toneWarning", title: reason || "所属分组凭据或上游目录均未就绪" };
  }
  if (row.pricingSyncStatus !== "synced") return { label: "可调用（旧价）", tone: "toneWarning", title: reason };
  return { label: "可调用", tone: "toneSuccess", title: reason };
}

function formatChannelCatalogCounts(row: Record<string, unknown>): string {
  const catalog = row.catalog as SsoAdminChannelCatalogSummary | null | undefined;
  const groupCount = typeof catalog?.groupCount === "number"
    ? catalog.groupCount
    : Array.isArray(catalog?.groups)
      ? catalog.groups.length
      : 0;
  const modelCount = typeof catalog?.modelCount === "number"
    ? catalog.modelCount
    : Array.isArray(row.models)
      ? row.models.length
      : 0;
  return `${groupCount} 个分组 · ${modelCount} 个模型`;
}

function formatChannelCatalogTime(row: Record<string, unknown>): string {
  const catalog = row.catalog as SsoAdminChannelCatalogSummary | null | undefined;
  if (catalog?.lastSuccessAt) return `同步：${formatDateTimeText(catalog.lastSuccessAt)}`;
  if (catalog?.lastAttemptAt) return `尝试：${formatDateTimeText(catalog.lastAttemptAt)}`;
  return "尚未同步";
}

function formatChannelCatalogTooltip(row: Record<string, unknown>): string {
  const catalog = row.catalog as SsoAdminChannelCatalogSummary | null | undefined;
  const parts = [
    formatChannelCatalogCounts(row),
    `最近成功：${formatDateTimeText(catalog?.lastSuccessAt)}`,
    `最近尝试：${formatDateTimeText(catalog?.lastAttemptAt)}`,
  ];
  if (catalog?.lastError) parts.push(`错误：${catalog.lastError}`);
  return parts.join(" · ");
}

function channelCatalogBadge(row: Record<string, unknown>): { label: string; tone: string; error?: string; title?: string } {
  const catalog = row.catalog as SsoAdminChannelCatalogSummary | null | undefined;
  const status = catalog?.syncStatus ?? (row.enabled === false ? "disabled" : "idle");
  const lastError = typeof catalog?.lastError === "string" && catalog.lastError ? catalog.lastError : undefined;
  if (row.enabled === false || status === "disabled") {
    return { label: "已停用", tone: "toneNeutral", error: lastError, title: lastError };
  }
  if (status === "synced") {
    return { label: "已同步", tone: "toneSuccess", error: lastError, title: lastError };
  }
  if (status === "stale") {
    return { label: "沿用旧目录", tone: "toneWarning", error: lastError, title: lastError };
  }
  if (status === "sourceInvalid") {
    return { label: "令牌失效", tone: "toneDanger", error: lastError, title: lastError || "访问令牌已失效" };
  }
  if (status === "error") {
    return { label: "同步失败", tone: "toneDanger", error: lastError, title: lastError || "目录同步失败" };
  }
  return { label: "待同步", tone: "toneInfo", error: lastError, title: lastError };
}

function extractGroupBinding(row: Record<string, unknown>): {
  sourceChannelId: string;
  channelName: string;
  upstreamGroupId: string;
} {
  const directChannelId = typeof row.sourceChannelId === "string" && row.sourceChannelId ? row.sourceChannelId.toLowerCase() : "";
  const directUpstreamId = typeof row.upstreamGroupId === "string" && row.upstreamGroupId ? row.upstreamGroupId : "";
  const directChannelName = typeof row.channelName === "string" && row.channelName ? row.channelName : "";
  if (directChannelId || directUpstreamId) {
    return {
      sourceChannelId: directChannelId,
      channelName: directChannelName || (directChannelId ? channelMap.value.get(directChannelId)?.name ?? "" : ""),
      upstreamGroupId: directUpstreamId,
    };
  }
  const legacyList = Array.isArray(row.assignments)
    ? (row.assignments as { sourceChannelId?: string; channelName?: string | null; upstreamGroupId?: string }[])
    : [];
  if (legacyList.length === 1) {
    const first = legacyList[0]!;
    const cid = typeof first.sourceChannelId === "string" ? first.sourceChannelId.toLowerCase() : "";
    return {
      sourceChannelId: cid,
      channelName: (typeof first.channelName === "string" && first.channelName) || (cid ? channelMap.value.get(cid)?.name ?? "" : ""),
      upstreamGroupId: typeof first.upstreamGroupId === "string" ? first.upstreamGroupId : "",
    };
  }
  return { sourceChannelId: "", channelName: "", upstreamGroupId: "" };
}

function formatGroupAssignmentDetail(row: Record<string, unknown>): string {
  const binding = extractGroupBinding(row);
  if (!binding.sourceChannelId || !binding.upstreamGroupId) {
    return "请在分组编辑中选择唯一上游渠道与上游分组";
  }
  const ch = channelMap.value.get(binding.sourceChannelId);
  if (!ch) return "所绑定的上游渠道不存在（映射已失效）";
  const catalog = ch.catalog;
  if (!catalog || catalog.syncStatus === "idle") return "上游渠道目录待同步";
  const ug = findUpstreamCatalogGroup(binding.sourceChannelId, binding.upstreamGroupId);
  if (!ug) {
    return Array.isArray(catalog.groups) && catalog.groups.length > 0
      ? "渠道目录中不存在该上游分组（映射已失效）"
      : (catalog.lastError || "上游渠道目录暂无分组数据");
  }
  const parts: string[] = [];
  if (ug.label && ug.label !== ug.id) parts.push(ug.label);
  parts.push(typeof ug.ratio === "number" ? `上游参考 ×${ug.ratio}` : "上游未标倍率");
  if (Array.isArray(ug.modelIds)) parts.push(`上游含 ${ug.modelIds.length} 个模型`);
  if (ug.subscriptionOnly) parts.push("订阅专属（不可选）");
  if (ug.autoRouting) parts.push("自动路由（不可选）");
  return parts.join(" · ");
}

function billingGroupStatus(row: Record<string, unknown>): { label: string; tone: string; detail?: string; title?: string } {
  const binding = extractGroupBinding(row);
  const syncError = typeof row.syncError === "string" && row.syncError ? row.syncError : "";
  const status = typeof row.syncStatus === "string" ? row.syncStatus : "idle";

  if (!binding.sourceChannelId || !binding.upstreamGroupId) {
    return {
      label: "待配置",
      tone: "toneWarning",
      detail: syncError || "未绑定上游渠道与分组",
      title: syncError || "尚未配置上游渠道与上游分组",
    };
  }

  const ch = channelMap.value.get(binding.sourceChannelId);
  if (!ch) {
    return {
      label: "映射失效",
      tone: "toneDanger",
      detail: syncError || "上游渠道不存在",
      title: syncError || "绑定的上游渠道已不存在",
    };
  }
  if (!ch.enabled) {
    return {
      label: "渠道已停用",
      tone: "toneWarning",
      detail: syncError || "所选上游渠道已停用",
      title: syncError || "所选上游渠道已停用",
    };
  }
  const catalog = ch.catalog;
  if (!catalog || catalog.syncStatus === "idle") {
    return {
      label: "目录待同步",
      tone: "toneInfo",
      detail: syncError || "等待渠道目录首次同步",
      title: syncError || "等待渠道目录首次同步",
    };
  }
  const ug = findUpstreamCatalogGroup(binding.sourceChannelId, binding.upstreamGroupId);
  if (!ug && Array.isArray(catalog.groups) && catalog.groups.length > 0) {
    return {
      label: "映射失效",
      tone: "toneDanger",
      detail: syncError || `目录中无分组「${binding.upstreamGroupId}」`,
      title: syncError || `渠道目录中不存在分组「${binding.upstreamGroupId}」`,
    };
  }
  if (ug && (ug.subscriptionOnly || ug.autoRouting)) {
    return {
      label: "分组不可用",
      tone: "toneDanger",
      detail: syncError || "订阅或自动路由分组不可用",
      title: syncError || "订阅专属或自动路由分组不能用于固定计费",
    };
  }
  if (status === "sourceInvalid" || catalog.syncStatus === "sourceInvalid") {
    return {
      label: "凭据失效",
      tone: "toneDanger",
      detail: syncError || catalog.lastError || "访问令牌或分组密钥失效",
      title: syncError || catalog.lastError || "访问令牌或分组密钥失效",
    };
  }
  if (status === "error") {
    return {
      label: "同步失败",
      tone: "toneDanger",
      detail: syncError || "分组凭据或目录同步失败",
      title: syncError || "分组凭据或目录同步失败",
    };
  }
  if (status === "stale" || catalog.syncStatus === "stale") {
    return {
      label: "沿用旧快照",
      tone: "toneWarning",
      detail: syncError || catalog.lastError || undefined,
      title: syncError || catalog.lastError || undefined,
    };
  }
  if (status === "synced") {
    return {
      label: "已就绪",
      tone: "toneSuccess",
      detail: syncError || undefined,
      title: syncError || undefined,
    };
  }
  return {
    label: "待同步",
    tone: "toneInfo",
    detail: syncError || undefined,
    title: syncError || undefined,
  };
}

// 缓存率 = 缓存读取 Token ÷ 输入 Token（OpenAI 用量语义，输入已含缓存读取）。
function tenantName(id: unknown): string {
  if (id === "coda" || id === "siteA" || id === "siteB") return tenantLabels[id];
  return typeof id === "string" && id ? id : "-";
}

function formatCacheRate(row: Record<string, unknown>): string {
  const input = Number(row.inputTokens ?? 0);
  if (!(input > 0)) return "-";
  return `${Number((Math.min(Number(row.cachedTokens ?? 0), input) / input * 100).toFixed(1))}%`;
}

function formatCell(row: Record<string, unknown>, key: string): string {
  if (activeSection.value === "models" && key === "mediaType") return mediaTypeLabels[String(row.mediaType)] ?? String(row.mediaType);
  if (activeSection.value === "models" && key === "billingMode") return billingModeLabels[String(row.billingMode)] ?? String(row.billingMode);
  if (activeSection.value === "orders" && key === "provider") {
    const channel = sectionMetaMap[providerSectionIds[String(row.provider)] ?? "payment"]?.shortLabel ?? String(row.provider);
    return `${channel} · ${payTypeLabels[String(row.payType)] ?? String(row.payType)}`;
  }
  if (key === "tenant") return tenantName(row.tenant);
  if (key === "cacheRate") return formatCacheRate(row);
  if (key === "rateSummary") {
    if (row.billingMode === "tokens") {
      const input = row.pricingInputPer1mText;
      const output = row.pricingOutputPer1mText;
      if (typeof input === "string" && input && typeof output === "string" && output) {
        return `基础单价：输入 ${input} · 输出 ${output} 积分/1M`;
      }
      return "基础单价待同步";
    }
    if (row.billingMode === "perCall" && row.pricingBillingExpr) {
      const usageRates = row.pricingUsageRates as SsoAdminUsageRate[] | null | undefined;
      return usageRates?.length
        ? `基础单价：${formatUsageRates(usageRates, "积分", Number(row.pricingPointsPerUsd ?? 1) || 1)}`
        : "任务用量表达式无法解析";
    }
    if (row.billingMode === "perCall") {
      const rate = row.pricingPerCallText;
      return typeof rate === "string" && rate ? `基础单价：${rate} 积分/次` : "基础单价待同步";
    }
    return "基础单价不可用";
  }
  if (key === "upstreamPricingSummary") {
    const parts: string[] = [];
    const rates = row.pricingTokenRates as SsoAdminTokenRates | null | undefined;
    if (row.billingMode === "tokens") {
      if (rates) {
        parts.push(`上游基础单价：${formatUpstreamRates(rates.base)}`);
        if (rates.longContext) parts.push(`长上下文档 ${formatUpstreamRates(rates.longContext)}`);
        if (rates.timeBased) parts.push("含时段加价，基础价为非高峰价");
      } else {
        parts.push("上游计费表达式不可用");
      }
    } else if (row.billingMode === "perCall" && row.pricingBillingExpr) {
      const usageRates = row.pricingUsageRates as SsoAdminUsageRate[] | null | undefined;
      parts.push(usageRates?.length ? `上游按用量计价：${formatUsageRates(usageRates, "美元")}` : "上游计费表达式不可用");
    } else if (row.billingMode === "perCall") {
      if (typeof row.pricingModelPrice === "number") parts.push(`上游基础单价：${row.pricingModelPrice} 美元/次`);
      else if (typeof row.pricingModelRatio === "number") parts.push(`上游按次倍率 ×${row.pricingModelRatio}（÷500 = ${row.pricingModelRatio / 500} 美元/次）`);
    }
    parts.push(formatGroupRatio(row));
    return parts.join(" · ");
  }
  if (key === "isPricingSource") {
    if (typeof row.isPricingSource === "boolean") return row.isPricingSource ? "定价来源" : "-";
    return String(row.id).toLowerCase() === pricingSyncState.value?.sourceChannelId?.toLowerCase() ? "定价来源" : "-";
  }
  if (key === "groupRatio") {
    if (typeof row.ratio !== "number") return "倍率待确认";
    const bps = Number(row.discountBps);
    if (!Number.isInteger(bps) || bps <= 0 || bps >= 10000) return `×${row.ratio}`;
    return `×${row.ratio} · ${formatBpsDiscount(bps)} → ×${discountedRatio(row.ratio, bps)}`;
  }
  if (key === "assignmentSummary") {
    const binding = extractGroupBinding(row);
    if (!binding.sourceChannelId || !binding.upstreamGroupId) return "未绑定上游";
    const channelLabel = binding.channelName || binding.sourceChannelId;
    return `${channelLabel} · ${binding.upstreamGroupId}`;
  }
  if (key === "tokensSummary") {
    return `${row.inputTokens ?? 0} / ${row.outputTokens ?? 0}`;
  }
  if (key === "afterSummary") {
    return summarizeObject(row.afterSummary);
  }
  const val = row[key];
  if (val === null || val === undefined || val === "") return "-";
  if (typeof val === "boolean") {
    if (key === "enabled") return val ? "已启用" : "已停用";
    if (key === "totpEnabled") {
      if (!val) return "否";
      const twoFactor = row.twoFactor as { totp?: boolean; passkey?: boolean } | undefined;
      return [twoFactor?.passkey && "通行密钥", twoFactor?.totp && "身份验证器"].filter(Boolean).join("、") || "是";
    }
    return val ? "是" : "否";
  }
  if (Array.isArray(val)) {
    if (key === "models") return `${val.length} 个模型`;
    return val.join(", ") || "-";
  }
  if (key === "createdAt" || key === "updatedAt" || key === "lastSeenAt") {
    return formatDateTime(String(val));
  }
  return String(val);
}

function replaceFormState(next: Record<string, unknown>) {
  for (const k of Object.keys(formState)) {
    delete formState[k];
  }
  Object.assign(formState, next);
}

function initDefaultFormForSection(section: SsoAdminSection) {
  selectedRowKey.value = null;
  if (section === "users") {
    replaceFormState({});
    return;
  }
  if (section === "packages") {
    replaceFormState({
      id: "",
      name: "",
      amountCents: "",
      points: "",
      bonusPoints: "0",
      sortOrder: 0,
      enabled: true,
    });
    return;
  }
  if (section === "models") {
    replaceFormState({});
    return;
  }
  if (section === "channels") {
    replaceFormState({
      id: "",
      name: "",
      baseUrl: "",
      originalBaseUrl: "",
      accessToken: "",
      accessTokenLast4: "",
      downloadOriginsText: "",
      enabled: true,
    });
    return;
  }
  if (section === "groups") {
    replaceFormState({
      id: generateUuid(),
      label: "",
      ratio: "1",
      discountBps: "10000",
      sourceChannelId: "",
      sourceChannelName: "",
      upstreamGroupId: "",
      originalSourceChannelId: "",
      originalUpstreamGroupId: "",
      syncError: "",
    });
    return;
  }
  if (section === "clients") {
    replaceFormState({
      clientId: "codaWorkbench",
      name: "",
      redirectUrisText: "",
      postLogoutRedirectUrisText: "",
      allowedTenants: ["coda", "siteA", "siteB"],
      enabled: true,
      rotateSecret: false,
    });
  }
}

function populateSingletonForm(section: SsoAdminSection, data: Record<string, unknown>) {
  if (section === "points") {
    replaceFormState({
      pointsPerYuan: String(data.pointsPerYuan ?? "1"),
      registerGift: String(data.registerGift ?? "0"),
      expiryDays: data.expiryDays !== null && data.expiryDays !== undefined ? String(data.expiryDays) : "",
    });
  } else if (section === "mail") {
    replaceFormState({
      configured: Boolean(data.configured),
      apiBaseUrl: String(data.apiBaseUrl ?? "https://api.resend.com"),
      from: String(data.from ?? ""),
      apiKeyLast4: String(data.apiKeyLast4 ?? ""),
      apiKey: "",
    });
  } else if (section === "turnstile") {
    const cap = (data.cap ?? {}) as Record<string, unknown>;
    const capLogin = (cap.login ?? {}) as Record<string, unknown>;
    const capRegister = (cap.register ?? {}) as Record<string, unknown>;
    const capReset = (cap.resetPassword ?? {}) as Record<string, unknown>;
    replaceFormState({
      enabled: Boolean(data.enabled),
      provider: data.provider === "cap" ? "cap" : "turnstile",
      siteKey: String(data.siteKey ?? ""),
      secretConfigured: Boolean(data.secretConfigured),
      secretKey: "",
      capOrigin: String(cap.origin ?? ""),
      capLoginSiteKey: String(capLogin.siteKey ?? ""),
      capLoginSecretConfigured: Boolean(capLogin.secretConfigured),
      capLoginSecretKey: "",
      capRegisterSiteKey: String(capRegister.siteKey ?? ""),
      capRegisterSecretConfigured: Boolean(capRegister.secretConfigured),
      capRegisterSecretKey: "",
      capResetSiteKey: String(capReset.siteKey ?? ""),
      capResetSecretConfigured: Boolean(capReset.secretConfigured),
      capResetSecretKey: "",
    });
  } else if (section === "registration") {
    replaceFormState({
      enabled: Boolean(data.enabled),
    });
  } else if (section === "relay") {
    replaceFormState({
      mode: data.mode === "worker" ? "worker" : "server",
      workerOrigin: String(data.workerOrigin ?? ""),
    });
  } else if (section === "payment") {
    replaceFormState({
      configured: Boolean(data.configured),
      enabled: Boolean(data.enabled),
      gatewayOrigin: String(data.gatewayOrigin ?? ""),
      pid: String(data.pid ?? ""),
      keyLast4: String(data.keyLast4 ?? ""),
      merchantKey: "",
      notifyUrl: String(data.notifyUrl ?? ""),
    });
  } else if (section === "rechargeOptions") {
    replaceFormState({
      customEnabled: Boolean(data.customEnabled),
      customMinYuan: String(data.customMinYuan ?? "1"),
      customMaxYuan: String(data.customMaxYuan ?? "10000"),
      presetYuanText: Array.isArray(data.presetYuan) ? (data.presetYuan as number[]).join(" ") : "",
    });
  } else if (section === "payAlipay") {
    replaceFormState({
      configured: Boolean(data.configured),
      enabled: Boolean(data.enabled),
      sandbox: Boolean(data.sandbox),
      appId: String(data.appId ?? ""),
      privateKey: "",
      alipayPublicKey: "",
      notifyUrl: String(data.notifyUrl ?? ""),
    });
  } else if (section === "payWechat") {
    replaceFormState({
      configured: Boolean(data.configured),
      enabled: Boolean(data.enabled),
      mchId: String(data.mchId ?? ""),
      appId: String(data.appId ?? ""),
      serialNo: String(data.serialNo ?? ""),
      publicKeyId: String(data.publicKeyId ?? ""),
      apiV3KeyLast4: String(data.apiV3KeyLast4 ?? ""),
      privateKey: "",
      apiV3Key: "",
      publicKey: "",
      notifyUrl: String(data.notifyUrl ?? ""),
    });
  } else if (section === "payStripe") {
    replaceFormState({
      configured: Boolean(data.configured),
      enabled: Boolean(data.enabled),
      secretKeyLast4: String(data.secretKeyLast4 ?? ""),
      webhookSecretLast4: String(data.webhookSecretLast4 ?? ""),
      secretKey: "",
      webhookSecret: "",
      notifyUrl: String(data.notifyUrl ?? ""),
    });
  }
}

function applyRowToForm(row: Record<string, unknown>) {
  const key = rowKey(row);
  selectedRowKey.value = key;
  const sec = editorSection.value;
  if (sec === "users") {
    replaceFormState({
      userId: String(row.id),
      tenant: String(row.tenant),
      displayName: String(row.displayName ?? ""),
      status: String(row.status ?? "active"),
      role: String(row.role ?? "user"),
      originalRole: String(row.role ?? "user"),
      balance: String(row.balance ?? "0"),
      password: "",
      adjustDelta: "",
      adjustNote: "",
      adjustRequestId: generateUuid(),
    });
  } else if (sec === "packages") {
    replaceFormState({
      id: String(row.id),
      name: String(row.name ?? ""),
      amountCents: String(row.amountCents ?? ""),
      points: String(row.points ?? ""),
      bonusPoints: String(row.bonusPoints ?? "0"),
      sortOrder: Number(row.sortOrder ?? 0),
      enabled: Boolean(row.enabled),
    });
  } else if (sec === "models") {
    replaceFormState({
      modelId: String(row.modelId ?? ""),
      label: String(row.label ?? ""),
      mediaType: String(row.mediaType ?? "text"),
      billingMode: row.billingMode,
      defaultMaxTokens: Number(row.defaultMaxTokens ?? 4096),
      specsJson: JSON.stringify(editableModelSpecs(row), null, 2),
      preferredProtocol: String(row.preferredProtocol ?? "auto"),
      supportedProtocols: Array.isArray(row.supportedProtocols) ? [...row.supportedProtocols] : [],
      enabled: Boolean(row.enabled),
    });
  } else if (sec === "channels") {
    const origins = Array.isArray(row.downloadOrigins) ? row.downloadOrigins : [];
    replaceFormState({
      id: String(row.id),
      name: String(row.name ?? ""),
      baseUrl: String(row.baseUrl ?? ""),
      originalBaseUrl: String(row.baseUrl ?? ""),
      accessTokenLast4: String(row.accessTokenLast4 ?? ""),
      accessToken: "",
      downloadOriginsText: origins.join("\n"),
      enabled: Boolean(row.enabled),
    });
  } else if (sec === "groups") {
    const binding = extractGroupBinding(row);
    replaceFormState({
      id: String(row.id ?? generateUuid()),
      label: String(row.label ?? ""),
      originalLabel: String(row.label ?? ""),
      ratio: typeof row.ratio === "number" ? String(row.ratio) : "",
      discountBps: typeof row.discountBps === "number" ? String(row.discountBps) : "10000",
      sourceChannelId: binding.sourceChannelId,
      sourceChannelName: binding.channelName,
      upstreamGroupId: binding.upstreamGroupId,
      originalSourceChannelId: binding.sourceChannelId,
      originalUpstreamGroupId: binding.upstreamGroupId,
      syncError: typeof row.syncError === "string" ? row.syncError : "",
    });
  } else if (sec === "clients") {
    const redirects = Array.isArray(row.redirectUris) ? row.redirectUris : [];
    const postLogouts = Array.isArray(row.postLogoutRedirectUris) ? row.postLogoutRedirectUris : [];
    const isOfficialClient = row.clientId === "codaWorkbench" || row.clientId === "codaDesktop";
    const tenants = isOfficialClient ? ["coda", "siteA", "siteB"] : ["coda"];
    replaceFormState({
      clientId: String(row.clientId),
      name: String(row.name ?? ""),
      redirectUrisText: redirects.join("\n"),
      postLogoutRedirectUrisText: postLogouts.join("\n"),
      allowedTenants: tenants,
      allowedScopes: Array.isArray(row.allowedScopes) ? [...row.allowedScopes] : [],
      enabled: Boolean(row.enabled),
      rotateSecret: false,
    });
  }
}

function editableModelSpecs(row: Record<string, unknown>): Record<string, unknown> {
  const specs = row.specs && typeof row.specs === "object" && !Array.isArray(row.specs)
    ? { ...(row.specs as Record<string, unknown>) }
    : {};
  delete specs.specPricing;
  return specs;
}

async function toggleModelEnabled(row: Record<string, unknown>, enabled: boolean) {
  if (saving.value) return;
  clearBanners();
  saving.value = true;
  setNavigationBlocked(true);
  try {
    await ssoAdminApi.save("models", {
      modelId: row.modelId,
      label: row.label,
      mediaType: row.mediaType,
      defaultMaxTokens: row.defaultMaxTokens,
      enabled,
      specs: editableModelSpecs(row),
    });
    await loadSection(true);
    noticeMessage.value = `已${enabled ? "启用" : "停用"}「${row.label}」。`;
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : "更新启用状态失败";
  } finally {
    saving.value = false;
    setNavigationBlocked(false);
  }
}

// 站点分组显示：对该站点全体用户生效，保存后下一次读取模型时即按新设置列出与路由。
async function toggleSiteGroupVisible(row: Record<string, unknown>, visible: boolean) {
  const expectedTenant = siteGroupSectionTenant[activeSection.value];
  if (saving.value || !expectedTenant || row.tenant !== expectedTenant) return;
  clearBanners();
  saving.value = true;
  setNavigationBlocked(true);
  try {
    await ssoAdminApi.save("siteGroups", { tenant: expectedTenant, groupId: row.groupId, hidden: !visible });
    await loadSection(true);
    noticeMessage.value = `已${visible ? "向用户显示" : "对用户隐藏"}「${row.groupId}」。`;
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : "更新分组显示失败";
  } finally {
    saving.value = false;
    setNavigationBlocked(false);
  }
}

function asUsageRow(row: Record<string, unknown>): SsoAdminUsageItem {
  return row as unknown as SsoAdminUsageItem;
}

function openUsageDetail(row: Record<string, unknown>) {
  lastUsageDetailTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  usageDetail.value = asUsageRow(row);
}

async function closeUsageDetail() {
  usageDetail.value = null;
  await nextTick();
  lastUsageDetailTrigger?.focus();
}

function openResolveFromDetail(item: SsoAdminUsageItem) {
  usageDetail.value = null;
  void openUsageResolveModal(item as unknown as Record<string, unknown>);
}

// 切换页面后焦点落到页面最上方的标题，单项配置卡片与定价卡片都在主表之前。
function focusPageHeading() {
  contentRef.value?.querySelector<HTMLElement>("h2[tabindex='-1']")?.focus();
}

async function openEditorModal() {
  lastEditorTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  groupDeleteConfirming.value = false;
  editorModalOpen.value = true;
  await nextTick();
  focusFirstAction(editorDialogRef.value);
}

async function closeEditorModal() {
  if (saving.value) return;
  editorModalOpen.value = false;
  groupDeleteConfirming.value = false;
  groupDeleteError.value = "";
  errorMessage.value = "";
  await nextTick();
  lastEditorTrigger?.focus();
}

async function startGroupDelete() {
  if (saving.value || !selectedRowKey.value) return;
  clearBanners();
  groupDeleteError.value = "";
  groupDeleteConfirming.value = true;
  await nextTick();
  focusFirstAction(editorDialogRef.value);
}

async function cancelGroupDelete() {
  if (saving.value) return;
  groupDeleteConfirming.value = false;
  groupDeleteError.value = "";
  await nextTick();
  focusFirstAction(editorDialogRef.value);
}

async function submitGroupDelete() {
  const groupId = String(formState.id ?? "");
  const label = String(formState.originalLabel ?? "");
  if (saving.value || !groupId || !selectedRowKey.value) return;
  clearBanners();
  groupDeleteError.value = "";
  saving.value = true;
  setNavigationBlocked(true);
  try {
    await ssoAdminApi.save("groups", { action: "delete", id: groupId });
    editorModalOpen.value = false;
    groupDeleteConfirming.value = false;
    await loadSection(true);
    noticeMessage.value = `已删除分组「${label}」。`;
    await nextTick();
    focusPageHeading();
  } catch (err) {
    groupDeleteError.value = err instanceof Error ? err.message : "删除分组失败";
  } finally {
    saving.value = false;
    setNavigationBlocked(false);
  }
}

function isResolvableUsage(row: Record<string, unknown>) {
  return activeSection.value === "usage" && row.resolvable === true;
}

function handleRowClick(row: Record<string, unknown>) {
  if (saving.value) return;
  if (isEditableListSection.value) selectRowForEdit(row);
  else if (activeSection.value === "usage") openUsageDetail(row);
}

async function openUsageResolveModal(row: Record<string, unknown>) {
  clearBanners();
  lastUsageResolveTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  usageResolveTarget.value = row as unknown as SsoAdminUsageItem;
  usageResolveDecision.value = "release";
  usageResolveNote.value = "";
  usageResolveError.value = "";
  usageResolveModalOpen.value = true;
  await nextTick();
  focusFirstAction(usageResolveDialogRef.value);
}

async function closeUsageResolveModal() {
  if (saving.value) return;
  usageResolveModalOpen.value = false;
  usageResolveError.value = "";
  await nextTick();
  lastUsageResolveTrigger?.focus();
}

async function submitUsageResolve() {
  const target = usageResolveTarget.value;
  if (saving.value || !target) return;
  usageResolveError.value = "";
  saving.value = true;
  setNavigationBlocked(true);
  usageResolveDialogRef.value?.focus();
  try {
    await ssoAdminApi.save("usage", {
      action: "resolve",
      usageId: target.id,
      decision: usageResolveDecision.value,
      note: usageResolveNote.value.trim(),
    });
    usageResolveModalOpen.value = false;
    noticeMessage.value = "未知用量已处置。";
    await loadSection(true);
    await nextTick();
    if (lastUsageResolveTrigger?.isConnected) lastUsageResolveTrigger.focus();
    else focusPageHeading();
  } catch (err) {
    usageResolveError.value = err instanceof Error ? err.message : "处置失败";
  } finally {
    saving.value = false;
    setNavigationBlocked(false);
    if (usageResolveModalOpen.value) {
      await nextTick();
      focusFirstAction(usageResolveDialogRef.value);
    }
  }
}

function handleUsageResolveKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, usageResolveDialogRef.value, () => void closeUsageResolveModal());
}

function selectRowForSection(section: SsoAdminSection, row: Record<string, unknown>) {
  if (saving.value) return;
  clearBanners();
  editorSection.value = section;
  applyRowToForm(row);
  void openEditorModal();
}

function startCreateForSection(section: SsoAdminSection) {
  if (loading.value || saving.value) return;
  clearBanners();
  editorSection.value = section;
  initDefaultFormForSection(section);
  void openEditorModal();
}

function selectRowForEdit(row: Record<string, unknown>) {
  selectRowForSection(activeSection.value, row);
}

function startCreateNew() {
  if (!supportsCreateNew.value) return;
  startCreateForSection(activeSection.value);
}

const hasUnsavedSiteSettingsChanges = computed(() => {
  const baseline = currentSiteSettings.value;
  return Boolean(baseline && siteSettingsDraftDeclaredOnly.value !== baseline.declaredModelsOnly);
});

watch(hasUnsavedSiteSettingsChanges, () => {
  setNavigationBlocked(saving.value || Boolean(syncingChannelId.value) || syncingPricingSource.value || Boolean(issuedSecretModal.value));
}, { flush: "sync" });

function syncSiteSettingsDraft(settings: SsoAdminSiteSettingsView) {
  siteSettingsDraftDeclaredOnly.value = settings.declaredModelsOnly;
}

function resetSiteSettingsDraft() {
  if (!currentSiteSettings.value) return;
  syncSiteSettingsDraft(currentSiteSettings.value);
}

async function submitSiteSettingsSave() {
  if (saving.value || savingSiteSettings.value || !currentSiteSettings.value) return;
  clearBanners();
  savingSiteSettings.value = true;
  saving.value = true;
  setNavigationBlocked(true);
  try {
    await ssoAdminApi.saveSiteSettings({
      tenant: currentSiteSettings.value.tenant,
      groupHeaders: ["X-Coda-Group"],
      declaredModelsOnly: siteSettingsDraftDeclaredOnly.value,
      expectedRevision: currentSiteSettings.value.revision,
    });
    await loadSection(true);
    noticeMessage.value = "站点运行参数已保存。";
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : "保存站点运行参数失败";
  } finally {
    savingSiteSettings.value = false;
    saving.value = false;
    setNavigationBlocked(false);
  }
}

function selectModelTenant(tenant: SsoAdminTenantId) {
  if (saving.value || siteModelsBusy.value || modelTenant.value === tenant) return;
  if (modelTenant.value === "coda" && hasUnsavedPricingSourceChanges.value) {
    errorMessage.value = "请先保存或放弃「全局定价来源」的未保存修改后再切换租户。";
    return;
  }
  clearBanners();
  modelTenant.value = tenant;
  navigate(tenant === "coda" ? "/sso/admin/models" : `/sso/admin/models?tenant=${tenant}`, true);
  if (tenant === "coda") {
    void loadSection(false);
  }
}

function selectUpstreamTenant(tenant: SsoAdminTenantId) {
  if (saving.value || upstreamTenant.value === tenant) return;
  if (hasUnsavedSiteSettingsChanges.value) {
    errorMessage.value = "请先保存或放弃「站点运行参数」的未保存修改后再切换租户。";
    return;
  }
  clearBanners();
  currentSiteSettings.value = null;
  upstreamTenant.value = tenant;
  upstreamGroupSearch.value = "";
  navigate(tenant === "coda" ? "/sso/admin/upstreams" : `/sso/admin/upstreams?tenant=${tenant}`, true);
  void loadSection(false);
}

function openPolicyModal(item: SsoAdminGroupPolicyRow) {
  if (saving.value) return;
  clearBanners();
  policyModalError.value = "";
  lastPolicyTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  policyCreateTenant.value = null;
  policyModalTarget.value = item;
  policyModalOpen.value = true;
}

function openCreateSitePolicyModal() {
  if (saving.value || upstreamTenant.value === "coda") return;
  clearBanners();
  policyModalError.value = "";
  lastPolicyTrigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  policyModalTarget.value = null;
  policyCreateTenant.value = upstreamTenant.value;
  policyModalOpen.value = true;
}

async function closePolicyModal() {
  if (saving.value) return;
  policyModalOpen.value = false;
  policyModalError.value = "";
  await nextTick();
  if (lastPolicyTrigger?.isConnected) lastPolicyTrigger.focus();
  else focusPageHeading();
}

async function submitPolicySave(payload: SsoAdminGroupPolicySaveInput) {
  if (saving.value) return;
  clearBanners();
  policyModalError.value = "";
  saving.value = true;
  setNavigationBlocked(true);
  try {
    await ssoAdminApi.saveGroupPolicy(payload);
    policyModalOpen.value = false;
    await loadSection(true);
    if (upstreamTenant.value === "coda") void refreshPendingModels();
    noticeMessage.value = payload.action === "reset" ? "已恢复为默认继承策略。" : "分组策略已保存。";
    await nextTick();
    if (lastPolicyTrigger?.isConnected) lastPolicyTrigger.focus();
    else focusPageHeading();
  } catch (err) {
    policyModalError.value = err instanceof Error ? err.message : "保存分组策略失败";
  } finally {
    saving.value = false;
    setNavigationBlocked(false);
  }
}

async function togglePolicyVisibility(item: SsoAdminGroupPolicyRow, visible: boolean) {
  if (saving.value) return;
  clearBanners();
  saving.value = true;
  setNavigationBlocked(true);
  const p = item.policy;
  try {
    await ssoAdminApi.save("groupPolicies", {
      action: "save",
      tenant: item.tenant,
      groupKey: item.groupKey,
      hidden: !visible,
      endpointMode: p.endpointMode,
      endpoints: p.endpointMode === "inherit" ? [] : p.endpoints,
      preferredEndpoint: p.preferredEndpoint,
      modelFilterMode: p.modelFilterMode,
      modelFilter: p.modelFilterMode === "all" ? [] : p.modelFilter,
      note: p.note,
      expectedRevision: p.revision,
    });
    await loadSection(true);
    const title = item.label || item.groupKey;
    noticeMessage.value = `已${visible ? "向用户显示" : "对用户隐藏"}「${title}」。`;
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : "更新分组显示状态失败";
  } finally {
    saving.value = false;
    setNavigationBlocked(false);
  }
}

function openSingletonEditor(section: SsoAdminSection) {
  const data = auxData.value[section];
  if (!data) return;
  clearBanners();
  editorSection.value = section;
  populateSingletonForm(section, data);
  void openEditorModal();
}

function handleGroupSourceChange() {
  // 切换来源渠道时清空上游分组，避免把旧渠道的分组 id 错绑到新渠道。
  formState.upstreamGroupId = "";
}

function handleClientIdPresetChange() {
  const cid = formState.clientId as SsoAdminClientId;
  if (cid === "codaDesktop") {
    formState.redirectUrisText = "http://127.0.0.1/oidc/callback";
    formState.allowedTenants = ["coda", "siteA", "siteB"];
    formState.rotateSecret = false;
  } else if (cid === "codaWorkbench") {
    formState.allowedTenants = ["coda", "siteA", "siteB"];
  } else {
    formState.allowedTenants = ["coda"];
  }
}

function splitLines(raw: unknown): string[] {
  return String(raw ?? "")
    .split(/\r?\n/)
    .map(s => s.trim())
    .filter(Boolean);
}

function buildPayloadForSection(section: SsoAdminSection): Record<string, unknown> {
  switch (section) {
    case "users": {
      const payload: Record<string, unknown> = {
        userId: String(formState.userId ?? "").trim(),
      };
      if (formState.originalRole !== "root") {
        payload.displayName = String(formState.displayName ?? "").trim();
        payload.status = formState.status;
        payload.role = formState.role;
        const nextPassword = typeof formState.password === "string" ? formState.password : "";
        if (nextPassword !== "") payload.password = nextPassword;
      }
      const adjustDelta = String(formState.adjustDelta ?? "").trim();
      const adjustNote = String(formState.adjustNote ?? "").trim();
      if (adjustDelta !== "" || adjustNote !== "") {
        if (!adjustDelta) throw new Error("请填写积分变动值");
        if (!adjustNote) throw new Error("请填写调账备注");
        payload.delta = adjustDelta;
        payload.note = adjustNote;
        payload.requestId = String(formState.adjustRequestId || generateUuid());
      }
      return payload;
    }
    case "points": {
      const rawExpiry = String(formState.expiryDays ?? "").trim();
      let expiryDays: number | null = null;
      if (rawExpiry !== "") {
        const parsed = Number(rawExpiry);
        if (!Number.isInteger(parsed) || parsed < 1 || parsed > 3650) {
          throw new Error("积分有效天数必须是 1 到 3650 之间的正整数，或留空表示永久有效");
        }
        expiryDays = parsed;
      }
      return {
        action: "config",
        pointsPerYuan: String(formState.pointsPerYuan ?? "").trim(),
        registerGift: String(formState.registerGift ?? "").trim(),
        expiryDays,
      };
    }
    case "packages": {
      const payload: Record<string, unknown> = {
        name: String(formState.name ?? "").trim(),
        amountCents: String(formState.amountCents ?? "").trim(),
        points: String(formState.points ?? "").trim(),
        bonusPoints: String(formState.bonusPoints ?? "0").trim(),
        sortOrder: Math.trunc(Number(formState.sortOrder ?? 0)),
        enabled: Boolean(formState.enabled),
      };
      if (formState.id) payload.id = String(formState.id).trim();
      return payload;
    }
    case "models": {
      let parsedSpecs: unknown = {};
      const rawSpecs = String(formState.specsJson ?? "").trim();
      if (rawSpecs) {
        try {
          parsedSpecs = JSON.parse(rawSpecs);
        } catch {
          throw new Error("模型能力规格 specs 必须是合法的 JSON 格式");
        }
      }
      if (!parsedSpecs || typeof parsedSpecs !== "object" || Array.isArray(parsedSpecs)) {
        throw new Error("模型能力规格 specs 必须是一个 JSON 对象");
      }
      if (!selectedRowKey.value) throw new Error("请选择服务端提供的模型进行编辑");
      const specsRecord: Record<string, unknown> = { ...(parsedSpecs as Record<string, unknown>) };
      if (Object.prototype.hasOwnProperty.call(specsRecord, "specPricing")) {
        throw new Error("模型能力规格不能包含价格配置");
      }
      return {
        modelId: selectedRowKey.value,
        label: String(formState.label ?? "").trim(),
        mediaType: formState.mediaType,
        defaultMaxTokens: Math.trunc(Number(formState.defaultMaxTokens ?? 4096)),
        enabled: Boolean(formState.enabled),
        specs: specsRecord,
        ...(formState.mediaType === "text" ? { preferredProtocol: String(formState.preferredProtocol ?? "auto") } : {}),
      };
    }
    case "channels": {
      const baseUrl = String(formState.baseUrl ?? "").trim();
      const rawAccessToken = String(formState.accessToken ?? "").trim();
      if (isChannelAccessTokenRequired.value && !rawAccessToken) {
        throw new Error(formState.id && isChannelBaseUrlChanged.value ? "修改上游服务地址时必须重新提供访问令牌" : "必须提供有效的访问令牌");
      }
      const payload: Record<string, unknown> = {
        name: String(formState.name ?? "").trim(),
        baseUrl,
        downloadOrigins: splitLines(formState.downloadOriginsText),
        enabled: Boolean(formState.enabled),
      };
      if (formState.id) payload.id = String(formState.id).trim();
      if (rawAccessToken) payload.accessToken = rawAccessToken;
      return payload;
    }
    case "groups": {
      const rawRatio = String(formState.ratio ?? "").trim();
      const ratio = Number(rawRatio);
      if (!rawRatio || !Number.isFinite(ratio) || ratio <= 0 || ratio > 1000) {
        throw new Error("分组计费倍率必须是大于 0 且不超过 1000 的有效数值");
      }
      const discountBps = Number(String(formState.discountBps ?? "").trim());
      if (!Number.isInteger(discountBps) || discountBps < 1 || discountBps > 10000) {
        throw new Error("倍率折扣基点须为 1–10000 的整数（10000 为原价）");
      }
      const sourceChannelId = String(formState.sourceChannelId ?? "").trim();
      const upstreamGroupId = String(formState.upstreamGroupId ?? "").trim();
      if (!sourceChannelId) throw new Error("请选择来源渠道");
      if (!upstreamGroupId) throw new Error("请选择上游分组");
      const payload: Record<string, unknown> = {
        label: String(formState.label ?? "").trim(),
        ratio,
        discountBps,
        sourceChannelId,
        upstreamGroupId,
      };
      if (formState.id) payload.id = String(formState.id).trim();
      return payload;
    }
    case "mail": {
      const payload: Record<string, unknown> = {
        apiBaseUrl: String(formState.apiBaseUrl ?? "").trim(),
        from: String(formState.from ?? "").trim(),
      };
      const rawKey = String(formState.apiKey ?? "").trim();
      if (rawKey) payload.apiKey = rawKey;
      return payload;
    }
    case "turnstile": {
      const capLoginSiteKey = String(formState.capLoginSiteKey ?? "").trim();
      const capRegisterSiteKey = String(formState.capRegisterSiteKey ?? "").trim();
      const capResetSiteKey = String(formState.capResetSiteKey ?? "").trim();
      const nonEmptyCapKeys = [capLoginSiteKey, capRegisterSiteKey, capResetSiteKey].filter(Boolean);
      if (new Set(nonEmptyCapKeys).size !== nonEmptyCapKeys.length) {
        throw new Error("Cap 登录、注册、重置密码必须使用各自独立的 Site Key");
      }
      const capLoginSecret = String(formState.capLoginSecretKey ?? "").trim();
      const capRegisterSecret = String(formState.capRegisterSecretKey ?? "").trim();
      const capResetSecret = String(formState.capResetSecretKey ?? "").trim();
      const payload: Record<string, unknown> = {
        enabled: Boolean(formState.enabled),
        provider: formState.provider === "cap" ? "cap" : "turnstile",
        siteKey: String(formState.siteKey ?? "").trim(),
        cap: {
          origin: String(formState.capOrigin ?? "").trim(),
          login: {
            siteKey: capLoginSiteKey,
            ...(capLoginSecret ? { secretKey: capLoginSecret } : {}),
          },
          register: {
            siteKey: capRegisterSiteKey,
            ...(capRegisterSecret ? { secretKey: capRegisterSecret } : {}),
          },
          resetPassword: {
            siteKey: capResetSiteKey,
            ...(capResetSecret ? { secretKey: capResetSecret } : {}),
          },
        },
      };
      const rawSecret = String(formState.secretKey ?? "").trim();
      if (rawSecret) payload.secretKey = rawSecret;
      return payload;
    }
    case "registration":
      return {
        enabled: Boolean(formState.enabled),
      };
    case "relay":
      return {
        mode: formState.mode === "worker" ? "worker" : "server",
        workerOrigin: String(formState.workerOrigin ?? "").trim(),
      };
    case "payment": {
      const payload: Record<string, unknown> = {
        enabled: Boolean(formState.enabled),
        gatewayOrigin: String(formState.gatewayOrigin ?? "").trim(),
        pid: String(formState.pid ?? "").trim(),
      };
      const rawKey = String(formState.merchantKey ?? "").trim();
      if (rawKey) payload.merchantKey = rawKey;
      return payload;
    }
    case "rechargeOptions": {
      const presetYuan = String(formState.presetYuanText ?? "")
        .split(/[\s,，、]+/)
        .filter(Boolean)
        .map(item => {
          if (!/^[0-9]{1,8}$/.test(item)) throw new Error(`快捷金额「${item}」需为整数元`);
          return Number(item);
        });
      const toYuan = (raw: unknown, label: string) => {
        const text = String(raw ?? "").trim();
        if (!/^[0-9]{1,8}$/.test(text) || Number(text) < 1) throw new Error(`${label}需为不小于 1 的整数元`);
        return Number(text);
      };
      return {
        customEnabled: Boolean(formState.customEnabled),
        customMinYuan: toYuan(formState.customMinYuan, "自定义金额下限"),
        customMaxYuan: toYuan(formState.customMaxYuan, "自定义金额上限"),
        presetYuan,
      };
    }
    case "payAlipay":
      return withSecrets({
        enabled: Boolean(formState.enabled),
        sandbox: Boolean(formState.sandbox),
        appId: String(formState.appId ?? "").trim(),
      }, ["privateKey", "alipayPublicKey"]);
    case "payWechat":
      return withSecrets({
        enabled: Boolean(formState.enabled),
        mchId: String(formState.mchId ?? "").trim(),
        appId: String(formState.appId ?? "").trim(),
        serialNo: String(formState.serialNo ?? "").trim(),
        publicKeyId: String(formState.publicKeyId ?? "").trim(),
      }, ["privateKey", "apiV3Key", "publicKey"]);
    case "payStripe":
      return withSecrets({ enabled: Boolean(formState.enabled) }, ["secretKey", "webhookSecret"]);
    case "clients": {
      const clientId = formState.clientId as SsoAdminClientId;
      const payload: Record<string, unknown> = {
        clientId,
        name: String(formState.name ?? "").trim(),
        redirectUris: clientId === "codaDesktop" ? ["http://127.0.0.1/oidc/callback"] : splitLines(formState.redirectUrisText),
        postLogoutRedirectUris: splitLines(formState.postLogoutRedirectUrisText),
        enabled: Boolean(formState.enabled),
        rotateSecret: clientId === "codaDesktop" ? false : Boolean(formState.rotateSecret),
      };
      if (clientId === "codaWorkbench" || clientId === "codaDesktop") {
        payload.allowedScopes = Array.isArray(formState.allowedScopes) && formState.allowedScopes.length ? formState.allowedScopes : ["openid", "profile", "email", "offline_access", "coda.gateway", "coda.workbench"];
        payload.allowedTenants = ["coda", "siteA", "siteB"];
      }
      return payload;
    }
    default:
      return {};
  }
}

// 密钥字段留空表示沿用已保存的值，只提交填写过的字段。
function withSecrets(base: Record<string, unknown>, keys: string[]): Record<string, unknown> {
  const payload = { ...base };
  for (const key of keys) {
    const value = String(formState[key] ?? "").trim();
    if (value) payload[key] = value;
  }
  return payload;
}

function normalizeLocalGroupsList(rawList: unknown): SsoAdminLocalGroupOption[] {
  if (!Array.isArray(rawList)) return [];
  const out: SsoAdminLocalGroupOption[] = [];
  for (const item of rawList) {
    if (!item || typeof item !== "object") continue;
    const rec = item as Record<string, unknown>;
    const id = typeof rec.id === "string" && rec.id ? rec.id.toLowerCase() : "";
    if (!id) continue;
    out.push({
      id,
      label: typeof rec.label === "string" && rec.label ? rec.label : id,
      ratio: typeof rec.ratio === "number" && Number.isFinite(rec.ratio) ? rec.ratio : null,
    });
  }
  return out;
}

async function loadSection(preserveSelection = false) {
  const revision = ++sectionLoadRevision;
  const sec = activeSection.value;
  // 使用统计页与站点模型声明页自己加载，不走通用的 /admin/read。
  if (sec === "telemetry" || (sec === "models" && modelTenant.value !== "coda")) {
    loading.value = false;
    return;
  }
  if (sec === "upstreams") {
    const tenant = upstreamTenant.value;
    loading.value = true;
    try {
      const [policyData, chData] = await Promise.all([
        ssoAdminApi.readGroupPolicies(tenant),
        tenant === "coda"
          ? ssoAdminApi.read<{ items?: SsoAdminChannelItem[]; pricingSync?: SsoAdminPricingSyncSummary }>("channels")
          : Promise.resolve(null),
      ]);
      if (revision !== sectionLoadRevision || sec !== activeSection.value || tenant !== upstreamTenant.value) return;
      groupPolicyRows.value = Array.isArray(policyData.items) ? policyData.items : [];
      if (policyData.tenant !== "coda") {
        const shouldSyncSiteSettingsDraft = !hasUnsavedSiteSettingsChanges.value || savingSiteSettings.value;
        currentSiteSettings.value = policyData.siteSettings;
        currentSiteLoginMode.value = policyData.loginMode;
        if (shouldSyncSiteSettingsDraft) syncSiteSettingsDraft(policyData.siteSettings);
      } else {
        currentSiteSettings.value = null;
      }
      if (chData && Array.isArray(chData.items)) {
        channelOptions.value = chData.items;
        if (chData.pricingSync) pricingSyncState.value = chData.pricingSync;
      }
      if (tenant === "coda") {
        localBillingGroups.value = normalizeLocalGroupsList(groupPolicyRows.value);
      }
    } catch (err) {
      if (revision === sectionLoadRevision && sec === activeSection.value) {
        errorMessage.value = err instanceof Error ? err.message : "加载上游与分组失败";
      }
    } finally {
      if (revision === sectionLoadRevision) loading.value = false;
    }
    return;
  }
  const siteTenant = siteGroupSectionTenant[sec];
  let readSection: SsoAdminApiSection;
  if (siteTenant) {
    readSection = "siteGroups";
  } else if (isApiSection(sec)) {
    readSection = sec;
  } else {
    loading.value = false;
    return;
  }
  loading.value = true;
  try {
    const [data, extraChannels, extraGroups, auxEntries] = await Promise.all([
      ssoAdminApi.read<Record<string, any>>(readSection, {
        limit: isPaginatedSection.value ? pageLimit.value : undefined,
        offset: isPaginatedSection.value ? pageOffset.value : undefined,
        tenant: siteTenant ?? (sec === "users" && filterTenant.value ? filterTenant.value : undefined),
        userId: (sec === "orders" || sec === "usage" || sec === "ledger") && filterUserId.value ? filterUserId.value : undefined,
        state: (sec === "orders" || sec === "usage") && filterState.value ? filterState.value : undefined,
        orderId: sec === "payNotifications" && filterOrderId.value ? filterOrderId.value : undefined,
      }),
      (sec === "models" || sec === "groups")
        ? ssoAdminApi.read<{ items?: SsoAdminChannelItem[] }>("channels").catch(() => null)
        : Promise.resolve(null),
      sec === "models"
        ? ssoAdminApi.read<{ items?: Record<string, unknown>[] }>("groups").catch(() => null)
        : Promise.resolve(null),
      Promise.all((adminMergedSections[sec] ?? []).map(async aux => [aux, await ssoAdminApi.read<Record<string, unknown>>(aux)] as const)),
    ]);
    if (revision !== sectionLoadRevision || sec !== activeSection.value) return;
    auxData.value = Object.fromEntries(auxEntries);
    if (data.pricingSync && typeof data.pricingSync === "object") {
      const ps = data.pricingSync as SsoAdminPricingSyncSummary;
      const keepDraft = pricingSourceDraftInitialized.value && hasUnsavedPricingSourceChanges.value;
      pricingSyncState.value = ps;
      savedPricingSourceBaseline.value = {
        sourceChannelId: ps.sourceChannelId ?? "",
        pointsPerUsd: ps.pointsPerUsd || "1",
      };
      if (!keepDraft) {
        pricingSourceChannelInput.value = ps.sourceChannelId ?? "";
        pricingSourceRateInput.value = ps.pointsPerUsd || "1";
        pricingSourceDraftInitialized.value = true;
      }
    }
    if ((sec === "models" || sec === "groups") && extraChannels && Array.isArray(extraChannels.items)) {
      channelOptions.value = extraChannels.items;
    } else if (sec === "channels" && Array.isArray(data.items)) {
      channelOptions.value = data.items as SsoAdminChannelItem[];
    }
    if (sec === "groups" && Array.isArray(data.items)) {
      localBillingGroups.value = normalizeLocalGroupsList(data.items);
    } else if (sec === "models") {
      const fromModels = normalizeLocalGroupsList(data.groups);
      const fromGroups = normalizeLocalGroupsList(extraGroups?.items);
      const mergedMap = new Map<string, SsoAdminLocalGroupOption>();
      for (const g of [...fromGroups, ...fromModels]) {
        mergedMap.set(g.id, g);
      }
      localBillingGroups.value = [...mergedMap.values()];
    }
    tableRows.value = Array.isArray(data.items) ? (data.items as Record<string, unknown>[]) : [];
    if (preserveSelection && selectedRowKey.value) {
      const matched = tableRows.value.find(r => rowKey(r) === selectedRowKey.value);
      if (matched && !editorModalOpen.value) {
        applyRowToForm(matched);
        return;
      }
      if (matched && editorModalOpen.value) {
        return;
      }
    }
    if (!editorModalOpen.value) {
      initDefaultFormForSection(sec);
    }
  } catch (err) {
    if (revision === sectionLoadRevision && sec === activeSection.value) {
      errorMessage.value = err instanceof Error ? err.message : "加载模块数据失败";
    }
  } finally {
    if (revision === sectionLoadRevision) loading.value = false;
  }
}

function handleNavToggle(event: Event) {
  navOpen.value = (event.target as HTMLDetailsElement).open;
}

function handleViewportChange(event: MediaQueryListEvent) {
  navOpen.value = !event.matches;
}

function switchSection(event: MouseEvent, section: SsoAdminSection) {
  if (saving.value) {
    event.preventDefault();
    return;
  }
  if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  event.preventDefault();
  if (activeSection.value === section) return;
  navigate(`/sso/admin/${section}`);
}

async function reloadCurrentSection() {
  clearBanners();
  void refreshPendingModels();
  if (activeSection.value === "telemetry") return telemetryPanelRef.value?.refresh();
  if (activeSection.value === "models" && modelTenant.value !== "coda") {
    return siteModelsPanelRef.value?.refresh();
  }
  await loadSection(true);
}

async function applyFilters() {
  clearBanners();
  pageOffset.value = 0;
  await loadSection(false);
}

async function resetFilters() {
  clearBanners();
  filterTenant.value = "";
  filterUserId.value = "";
  filterOrderId.value = "";
  filterState.value = "";
  pageOffset.value = 0;
  await loadSection(false);
}

async function changePage(deltaPages: number) {
  const nextOffset = Math.max(0, pageOffset.value + deltaPages * pageLimit.value);
  if (nextOffset === pageOffset.value) return;
  clearBanners();
  pageOffset.value = nextOffset;
  await loadSection(false);
}

function resetPricingSourceDraft() {
  const base = savedPricingSourceBaseline.value;
  const ps = pricingSyncState.value;
  pricingSourceChannelInput.value = base?.sourceChannelId ?? ps?.sourceChannelId ?? "";
  pricingSourceRateInput.value = base?.pointsPerUsd ?? ps?.pointsPerUsd ?? "1";
  setNavigationBlocked(saving.value || Boolean(syncingChannelId.value) || syncingPricingSource.value);
}

async function submitPricingSourceConfig() {
  if (loading.value || syncingPricingSource.value || saving.value) return;
  if (!/^[1-9][0-9]{0,9}$/.test(pricingSourceRateInput.value)) {
    errorMessage.value = "每 1 美元折算积分必须是 1 到 1000000000 之间的正整数（默认 1，即 1 积分 = 500000 quota）";
    return;
  }
  clearBanners();
  syncingPricingSource.value = true;
  setNavigationBlocked(true);
  try {
    const sourceId = pricingSourceChannelInput.value.trim() ? pricingSourceChannelInput.value.trim() : null;
    const res = await ssoAdminApi.setPricingSource(sourceId, pricingSourceRateInput.value);
    pricingSyncState.value = res.pricingSync;
    savedPricingSourceBaseline.value = {
      sourceChannelId: res.pricingSync.sourceChannelId ?? "",
      pointsPerUsd: res.pricingSync.pointsPerUsd || "1",
    };
    pricingSourceChannelInput.value = res.pricingSync.sourceChannelId ?? "";
    pricingSourceRateInput.value = res.pricingSync.pointsPerUsd || "1";
    pricingSourceDraftInitialized.value = true;
    await loadSection(true);
    void refreshPendingModels();
    if (!sourceId) {
      noticeMessage.value = "已解除定价来源绑定，当前不提供 Coda Bot 模型。";
    } else if (
      res.pricingSync.syncStatus === "succeeded" ||
      res.pricingSync.syncStatus === "synced" ||
      res.pricingSync.syncStatus === "partial" ||
      res.pricingSync.syncStatus === "stale"
    ) {
      const counts = res.pricingSync.counts;
      noticeMessage.value = `全局定价来源已保存并同步：已列出 ${counts.listed} 个模型，可路由 ${counts.routable} 个，未就绪 ${counts.unrouted} 个。`;
    } else {
      errorMessage.value = res.pricingSync.lastError || "同步默认定价来源失败，已保留最近一次可验证价格";
    }
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : "更新默认定价来源失败";
  } finally {
    syncingPricingSource.value = false;
    setNavigationBlocked(false);
  }
}

async function triggerSyncPricingNow() {
  if (syncingPricingSource.value || saving.value || hasUnsavedPricingSourceChanges.value) return;
  clearBanners();
  syncingPricingSource.value = true;
  setNavigationBlocked(true);
  try {
    const res = await ssoAdminApi.syncPricingNow();
    pricingSyncState.value = res.pricingSync;
    await loadSection(true);
    void refreshPendingModels();
    if (
      res.pricingSync.syncStatus === "succeeded" ||
      res.pricingSync.syncStatus === "synced" ||
      res.pricingSync.syncStatus === "partial" ||
      res.pricingSync.syncStatus === "stale"
    ) {
      const counts = res.pricingSync.counts;
      noticeMessage.value = `已完成基础价格同步：已列出 ${counts.listed} 个模型，可路由 ${counts.routable} 个，未就绪 ${counts.unrouted} 个。`;
    } else {
      errorMessage.value = res.pricingSync.lastError || "立即同步失败，已保留最近一次可验证价格";
    }
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : "立即同步失败";
  } finally {
    syncingPricingSource.value = false;
    setNavigationBlocked(false);
  }
}

async function refreshChannelCatalog(row: Record<string, unknown>) {
  const channelId = String(row.id ?? "").trim();
  if (!channelId || syncingChannelId.value || saving.value) return;
  const accessTokenLast4 = String(row.accessTokenLast4 ?? "");
  if (!accessTokenLast4 || accessTokenLast4 === "invalid") {
    clearBanners();
    errorMessage.value = "该渠道缺少有效访问令牌，请先编辑并保存访问令牌后再刷新目录。";
    return;
  }
  clearBanners();
  syncingChannelId.value = channelId;
  setNavigationBlocked(true);
  try {
    await ssoAdminApi.syncChannelCatalog(channelId);
    await loadSection(true);
    void refreshPendingModels();
    noticeMessage.value = `已刷新渠道「${row.name ?? channelId}」的分组与模型目录。`;
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : "刷新渠道目录失败";
    await loadSection(true);
  } finally {
    syncingChannelId.value = "";
    setNavigationBlocked(false);
  }
}

async function submitSave() {
  const sec = editorSection.value;
  if (saving.value || !isApiSection(sec)) return;
  clearBanners();
  saving.value = true;
  setNavigationBlocked(true);
  try {
    const payload = buildPayloadForSection(sec);
    const res = await ssoAdminApi.save<Record<string, any>>(sec, payload);
    const issuedSecret = sec === "clients" && typeof res?.clientSecret === "string" && res.clientSecret
      ? { clientId: String(res.clientId ?? payload.clientId ?? ""), secret: res.clientSecret }
      : null;
    if (!isSingletonEditor.value && res && typeof res === "object") {
      const savedKey = rowKey(res);
      if (savedKey) selectedRowKey.value = savedKey;
    }
    await loadSection(true);
    editorModalOpen.value = false;
    // 填写能力规格后模型可能已显式登记，重新读取待登记清单。
    if (sec === "models") void refreshPendingModels();
    if (sec === "users" && typeof res?.balanceAfter === "string") {
      noticeMessage.value = `已保存，当前积分余额：${res.balanceAfter}${res.idempotent ? "（幂等重放）" : ""}`;
    } else if (sec === "points") {
      noticeMessage.value = "积分规则配置已保存。";
    } else if (sec === "payAlipay" || sec === "payWechat" || sec === "payStripe" || sec === "payment") {
      noticeMessage.value = `${sectionMetaMap[sec].label}配置已保存，密钥已加密存储。`;
    } else {
      noticeMessage.value = "保存成功。";
    }
    if (issuedSecret) {
      lastFocusedElement = lastEditorTrigger;
      issuedSecretModal.value = issuedSecret;
      await nextTick();
      focusFirstAction(secretDialogRef.value);
    } else {
      await nextTick();
      lastEditorTrigger?.focus();
    }
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : "保存失败";
  } finally {
    saving.value = false;
    if (!issuedSecretModal.value) setNavigationBlocked(false);
  }
}

function handleEditorDialogKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, editorDialogRef.value, () => void closeEditorModal());
}

function handleDialogKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, secretDialogRef.value, () => void closeSecretModal());
}

async function closeSecretModal() {
  issuedSecretModal.value = null;
  setNavigationBlocked(false);
  await nextTick();
  lastFocusedElement?.focus();
}

watch(upstreamRouteTenant, tenant => {
  if (activeSection.value === "upstreams" && upstreamTenant.value !== tenant) {
    currentSiteSettings.value = null;
    upstreamTenant.value = tenant;
    upstreamGroupSearch.value = "";
    void loadSection(false);
  }
});

watch(modelsRouteTenant, tenant => {
  if (activeSection.value === "models" && modelTenant.value !== tenant) {
    modelTenant.value = tenant;
    if (tenant === "coda") {
      void loadSection(false);
    }
  }
});

watch(() => props.section, section => {
  if (activeSection.value === section) return;
  editorModalOpen.value = false;
  policyModalOpen.value = false;
  siteModelsDialogOpen.value = false;
  usageResolveModalOpen.value = false;
  usageDetail.value = null;
  clearBanners();
  activeSection.value = section;
  if (section === "upstreams") {
    currentSiteSettings.value = null;
    upstreamTenant.value = upstreamRouteTenant.value;
    upstreamGroupSearch.value = "";
  }
  if (section === "models") {
    modelTenant.value = modelsRouteTenant.value;
  }
  if (mobileNav.matches) navOpen.value = false;
  pageOffset.value = 0;
  filterTenant.value = "";
  filterUserId.value = "";
  filterOrderId.value = "";
  filterState.value = "";
  modelGroupFilter.value = "";
  modelSearchQuery.value = "";
  tableRows.value = [];
  auxData.value = {};
  initDefaultFormForSection(section);
  void loadSection(false);
  window.scrollTo({ top: 0 });
  void nextTick(focusPageHeading);
}, { flush: "sync" });

onMounted(() => {
  mobileNav.addEventListener("change", handleViewportChange);
  document.title = `${pageLabel.value} · Coda Bot 管理后台`;
  initDefaultFormForSection(activeSection.value);
  loadSection(false);
  void refreshPendingModels();
});

onUnmounted(() => {
  sectionLoadRevision++;
  setRouterNavigationBlocked(false);
  mobileNav.removeEventListener("change", handleViewportChange);
});

watch(pageLabel, label => {
  document.title = `${label} · Coda Bot 管理后台`;
});
</script>

<style lang="scss" scoped>
.adminShell {
  --adminTopbarHeight: 56px;
  width: 100%;
  min-height: 100dvh;
}

.adminTopbar {
  position: sticky;
  top: 0;
  z-index: var(--uiZSticky);
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--uiSpace8) var(--uiSpace16);
  min-height: var(--adminTopbarHeight);
  padding: var(--uiSpace8) var(--uiSpace32);
  background: var(--uiBgSurface);
}

.adminTopbarTitle {
  min-width: 0;
  display: flex;
  flex-direction: column;
}

.adminTopbarTitle h1 {
  font-size: var(--uiFontTitle);
  line-height: var(--uiLineTitle);
}

.adminBody {
  width: 100%;
  max-width: 1600px;
  margin: 0 auto;
  padding: var(--uiSpace24) var(--uiSpace32) var(--uiSpace48);
  display: grid;
  grid-template-columns: 176px minmax(0, 1fr);
  gap: var(--uiSpace32);
  align-items: start;
}

.adminSidebar {
  position: sticky;
  top: calc(var(--adminTopbarHeight) + var(--uiSpace24));
  align-self: start;
  max-height: calc(100dvh - var(--adminTopbarHeight) - var(--uiSpace48));
  overflow-y: auto;
}

.adminNavCard {
  padding: 0;
}

.adminNavDisclosure > summary {
  display: none;
}

.adminNavGrid {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace24);
}

.adminNavGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.adminNavGroupLabel {
  padding: 0 var(--uiSpace12);
  color: color-mix(in oklch, var(--uiBrandText) 70%, var(--uiTextTertiary));
  font-size: var(--uiFontLabel);
  font-weight: 600;
  letter-spacing: 0.04em;
  line-height: var(--uiLineLabel);
}

.adminNavPills {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}

.navPillButton {
  display: flex;
  align-items: center;
  min-height: 36px;
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusFull);
  color: var(--uiTextSecondary);
  background: transparent;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-decoration: none;
  transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), color var(--uiDurationInstant) var(--uiEaseStandard);
}

.navPillButton:hover {
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  text-decoration: none;
}

.navPillButton:focus-visible {
  outline: none;
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrandTintStrong);
  color: var(--uiTextPrimary);
  text-decoration: none;
}

.activeNavPill {
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font-weight: 600;
}

.activeNavPill:hover {
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
}

.activeNavPill:focus-visible {
  background: var(--uiBrandTintStrong);
  color: var(--uiTextPrimary);
}

.adminContentGrid {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace20);
}

.adminMainPane {
  min-width: 0;
}

.upstreamSwitchCard {
  padding: var(--uiSpace16) var(--uiSpace24);

  .panelHeader {
    align-items: center;
  }
}

.upstreamTenantBar {
  flex: 0 1 auto;

  button {
    flex: 0 0 auto;
    min-width: 96px;
  }
}

.dialogSubtitle {
  margin-top: var(--uiSpace2);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  overflow-wrap: anywhere;
}

.dialogSurface form > .buttonRow {
  display: flex;
  flex-direction: column-reverse;
  align-items: stretch;
  gap: var(--uiSpace8);
  margin-top: var(--uiSpace4);
}

.dialogSurface form > .buttonRow > button {
  width: 100%;
  min-height: 40px;
  font-size: var(--uiFontBody);
  line-height: var(--uiLineBody);
}

.editorDialogSurface .inlineRow {
  flex-direction: column;
  align-items: stretch;
}

.filterBar {
  align-items: stretch;
  gap: var(--uiSpace16);
}

.filterControls {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: var(--uiSpace12);
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
}

.filterControls > label {
  flex: 1 1 220px;
  max-width: 360px;
}

.filterActions {
  flex: 0 0 auto;
  margin-left: auto;
}

.paginationBar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--uiSpace12);
}

.pageStatus {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.tableWrap {
  width: 100%;
  overflow-x: auto;
  border-radius: var(--uiRadiusMd);
}

.adminTable {
  width: 100%;
  min-width: 760px;
  border-collapse: separate;
  border-spacing: 0;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-align: left;
}

.adminTable th,
.adminTable td {
  padding: var(--uiSpace12) var(--uiSpace16);
  border-bottom: 1px solid var(--uiBorderSubtle);
  vertical-align: middle;
  white-space: nowrap;
}

.adminTable th {
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  font-weight: 600;
}

.adminTable td {
  height: 52px;
}

.adminTable tbody tr:last-child td {
  border-bottom: 0;
}

.adminTable tbody tr:hover {
  background: var(--uiFillSubtle);
}

.adminTable .codeBadge {
  display: inline-block;
  max-width: 280px;
  padding: var(--uiSpace2) var(--uiSpace6);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  white-space: normal;
}

.adminTable button {
  min-height: 30px;
  padding: var(--uiSpace4) var(--uiSpace12);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.tableActionButtons {
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
}

.editableRow {
  cursor: pointer;
}

.adminTable tbody tr:focus-visible {
  outline: none;
  background: var(--uiBrandTintStrong);
}

.usageResolveSummary {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  gap: var(--uiSpace8) var(--uiSpace16);
  margin: 0;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.usageResolveSummary dt {
  color: var(--uiTextSecondary);
}

.usageResolveSummary dd {
  margin: 0;
  color: var(--uiTextPrimary);
  overflow-wrap: anywhere;
}

.usageResolveLegend {
  padding: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.usageResolveChoice {
  flex-direction: row;
  align-items: center;
  gap: var(--uiSpace8);
  min-height: 44px;
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  color: var(--uiTextPrimary);
  transition: background-color var(--uiDurationInstant) var(--uiEaseStandard);
}

.usageResolveChoice:has(> input:focus-visible) {
  background: var(--uiBrandTintStrong);
}

.usageResolveChoice input {
  width: 16px;
  height: 16px;
  min-height: 16px;
  flex: 0 0 16px;
  padding: 0;
  accent-color: var(--uiBrand);
}

.selectedRow,
.adminTable tbody .selectedRow:hover {
  background: var(--uiBrandTint);
}

.emptyCell {
  padding: var(--uiSpace32);
  color: var(--uiTextTertiary);
  text-align: center;
}

.summaryDlGrid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(160px, 1fr));
  gap: var(--uiSpace12);
}

.summaryCardItem {
  min-width: 0;
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace6);
  text-align: left;
}

.interactiveSummaryCard:hover:not(:disabled) {
  background: var(--uiFillDefault);
}

.summaryCardItem .codeBadge {
  padding: 0;
  background: transparent;
  font-family: var(--uiFontSans);
  font-size: var(--uiFontTitleSm);
  font-weight: 600;
  line-height: var(--uiLineTitleSm);
}

.pricingSyncCard,
.auxConfigCard {
  gap: var(--uiSpace16);
}

.pricingSyncHeader {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
}

.pricingSyncForm {
  display: flex;
  flex-direction: row;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: var(--uiSpace12);
}

.pricingSourceField {
  flex: 1 1 240px;
}

.pricingRateField {
  flex: 0 0 112px;
}

.pricingSyncForm button {
  white-space: nowrap;
}

.pricingSyncActions {
  flex: 0 0 auto;
  margin-left: auto;
  flex-wrap: nowrap;
}

.pendingModelNotice {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  color: var(--uiTextSecondary);

  button {
    margin-left: auto;
  }
}

.pricingSyncMeta {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace8) var(--uiSpace32);
  margin: 0;
  padding: var(--uiSpace12) var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
}

.pricingSyncMeta > div {
  display: flex;
  align-items: baseline;
  gap: var(--uiSpace8);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  white-space: nowrap;
}

.pricingSyncMeta dt {
  color: var(--uiTextSecondary);
}

.pricingSyncMeta dd {
  margin: 0;
  color: var(--uiTextPrimary);
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.modelSearchFilter,
.modelGroupFilter {
  flex-direction: row;
  align-items: center;
  gap: var(--uiSpace12);
  white-space: nowrap;
}

.modelSearchFilter input {
  width: auto;
  min-width: 180px;
}

.modelGroupFilter select {
  width: auto;
  min-width: 200px;
}

.statusBadge {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  padding: var(--uiSpace2) var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  font-size: var(--uiFontLabel);
  font-weight: 600;
  line-height: var(--uiLineBodySm);
  white-space: nowrap;
}

.statusBadge::before {
  content: "";
  width: 6px;
  height: 6px;
  border-radius: var(--uiRadiusFull);
  background: currentColor;
}

.toneSuccess {
  background: var(--uiSuccessTint);
  color: var(--uiSuccessText);
}

.toneWarning {
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
}

.toneDanger {
  background: var(--uiDangerTint);
  color: var(--uiDangerText);
}

.toneInfo {
  background: var(--uiInfoTint);
  color: var(--uiInfoText);
}

.toneNeutral {
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
}

.stackedCell {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  line-height: var(--uiLineBodySm);
  font-variant-numeric: tabular-nums;
}

.stackedCell .mutedText {
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.catalogErrorText {
  max-width: 300px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--uiDangerText);
}

.tableSwitch {
  min-height: 0;
}

.tableSwitch :deep(.switchLabel) {
  display: none;
}

.adminTable.usageAdminTable th,
.adminTable.usageAdminTable td {
  padding: var(--uiSpace8) var(--uiSpace6);
}

.adminTable.usageAdminTable th:first-child,
.adminTable.usageAdminTable td:first-child {
  padding-left: var(--uiSpace12);
}

.adminTable.usageAdminTable th:last-child,
.adminTable.usageAdminTable td:last-child {
  padding-right: var(--uiSpace12);
}

@media (max-width: 1280px) {
  .adminTopbar {
    padding-inline: var(--uiSpace24);
  }

  .adminBody {
    padding-inline: var(--uiSpace24);
    grid-template-columns: 168px minmax(0, 1fr);
    gap: var(--uiSpace24);
  }
}

@media (max-width: 1100px) {
  .adminBody {
    grid-template-columns: minmax(0, 1fr);
  }

  .adminSidebar {
    position: static;
    max-height: none;
    overflow: visible;
  }

  .adminNavGrid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--uiSpace16);
  }
}

@media (max-width: 760px) {
  .adminTopbar {
    padding: var(--uiSpace8) var(--uiSpace12);
  }

  .adminTopbar .buttonRow {
    justify-content: flex-start;
  }

  .adminBody {
    padding: var(--uiSpace16) var(--uiSpace12) calc(var(--uiSpace32) + env(safe-area-inset-bottom, 0px));
    gap: var(--uiSpace16);
  }

  .adminMainPane {
    padding: var(--uiSpace20) var(--uiSpace16);
  }

  .adminNavDisclosure > summary {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    min-height: 44px;
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillDefault);
    font-size: var(--uiFontTitleSm);
    line-height: var(--uiLineTitleSm);
    font-weight: 600;
    cursor: pointer;
  }

  .adminNavDisclosure > summary .mutedText {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .adminNavDisclosure > summary:focus-visible {
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  }

  .adminNavDisclosure[open] > summary {
    margin-bottom: var(--uiSpace16);
  }

  .adminNavGrid {
    grid-template-columns: minmax(0, 1fr);
    gap: var(--uiSpace16);
  }

  .navPillButton {
    min-height: 44px;
  }

  .filterControls {
    padding: var(--uiSpace12);
  }

  .filterControls > label {
    flex-basis: 100%;
    max-width: none;
  }

  .filterActions {
    width: 100%;
    margin-left: 0;
    justify-content: flex-start;
  }

  .summaryDlGrid {
    grid-template-columns: minmax(0, 1fr);
  }

  .pricingSourceField,
  .pricingRateField,
  .modelSearchFilter,
  .modelGroupFilter {
    flex: 1 1 100%;
  }

  .pricingSyncActions {
    margin-left: 0;
    flex-wrap: wrap;
  }

  .tableActionButtons {
    flex-wrap: wrap;
  }

  .adminTable button {
    min-height: 44px;
  }
}

.siteSettingsCard {
  gap: var(--uiSpace16);
}

.siteSettingsMetaRow {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
}

.siteSettingsForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
}

.siteHeaderFieldset {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  margin: 0;
  padding: 0;
  border: 0;
}

.siteFieldLegend {
  padding: 0;
  margin-bottom: var(--uiSpace4);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 600;
  line-height: var(--uiLineLabel);
}

.siteHeaderCheckList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
}

.siteHeaderCheckRow {
  display: flex;
  flex-direction: row;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
  min-height: 36px;
  padding: var(--uiSpace6) var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  color: var(--uiTextPrimary);
  cursor: pointer;
  transition: background-color var(--uiDurationInstant) var(--uiEaseStandard);
}

.siteHeaderCheckRow:hover {
  background: var(--uiFillSubtle);
}

.siteFieldErrorRow {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  margin: 0;
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusSm);
  background: var(--uiDangerTint);
  color: var(--uiDangerText);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  svg {
    color: var(--uiDangerIcon);
    flex-shrink: 0;
    margin-top: var(--uiSpace2);
  }
}

.siteTransitionNotice {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusSm);
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  svg {
    color: var(--uiWarningIcon);
    flex-shrink: 0;
    margin-top: var(--uiSpace2);
  }
}

.siteSwitchBlock {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  padding-top: var(--uiSpace4);
}
</style>
