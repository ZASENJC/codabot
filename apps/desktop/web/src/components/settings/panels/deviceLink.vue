<template>
  <div class="deviceLink" :aria-busy="loading">
    <loadingMask :loading="loading" />
    <div class="settingRow" aria-labelledby="linkModesTitle">
      <div class="settingRowText">
        <div id="linkModesTitle" class="settingRowTitle">两种连接方式</div>
        <ul class="settingRowDesc modeList">
          <li>账号接力：登录同一账号即可连接，内网直连、外出走云端中继；只能用账号站点模型。</li>
          <li>配对连接：同一 Wi-Fi 或自部署公网 HTTPS，扫码配对；可用自定义模型，已登录时也可用账号模型。未登录时只能用这种方式。</li>
          <li>两种都可用时，优先配对连接。</li>
        </ul>
      </div>
    </div>

    <template v-if="isRemoteConnection">
      <div class="settingRow" aria-label="当前连接设备">
        <div class="settingRowText">
          <div class="settingRowTitle">{{ mobileConnection.name || "Coda Bot" }}</div>
          <div class="settingRowDesc">
            <template v-if="mobileConnection.kind === 'relay'">
              {{ mobileConnection.transport === 'lan' ? `账号接力 · 内网直连（${mobileConnection.url}）· 仅账号站点模型` : '账号接力 · 云端中继 · 仅账号站点模型' }}
            </template>
            <template v-else>
              配对连接（<code dir="ltr">{{ mobileConnection.url }}</code>）· 可用自定义模型与账号模型
            </template>
          </div>
          <div v-if="mobileConnection.primaryDirectory" class="settingRowDesc">
            主工作区目录：<code dir="ltr">{{ mobileConnection.primaryDirectory }}</code>
          </div>
          <div v-if="!isStandaloneApp && mobileConnection.kind !== 'relay'" class="settingRowDesc">
            配对连接不支持远程控制，请使用同账号接力。
          </div>
        </div>
        <div class="settingRowControl">
          <span class="settingTag">{{ mobileConnectionLabel }}</span>
          <actionButton
            v-if="!isStandaloneApp && mobileConnection.kind === 'relay'"
            variant="secondary"
            size="medium"
            compactTouch
            :disabled="saving || mobileConnection.online === false"
            @click="openCurrentRelayRemoteDesktop"
          >
            <icon-screen-share :size="16" aria-hidden="true" />
            <span>远程桌面</span>
          </actionButton>
          <actionButton
            v-if="mobileConnection.kind === 'relay' && mobileConnection.pairedConnection"
            variant="secondary"
            size="medium"
            compactTouch
            :loading="saving"
            @click="reconnectSavedDirect"
          >
            切换为配对连接
          </actionButton>
          <actionButton variant="ink" size="medium" compactTouch :loading="saving" @click="disconnectRemote(false)">断开并独立运行</actionButton>
          <actionButton
            v-if="mobileConnection.kind !== 'relay' || mobileConnection.pairedConnection"
            variant="danger"
            size="medium"
            compactTouch
            :loading="saving"
            @click="disconnectRemote(true)"
          >
            <icon-trash v-if="!saving" :size="16" aria-hidden="true" />
            <span>清除配对记录并断开</span>
          </actionButton>
        </div>
      </div>

      <div v-if="onlinePeerDevices.length" class="settingRow" aria-label="切换为同账号接力">
        <div class="settingRowText">
          <div class="settingRowTitle">切换到账号接力</div>
          <div class="settingRowDesc">切换后只能用账号站点模型。</div>
        </div>
        <div class="settingRowControl">
          <actionButton
            v-for="peer in onlinePeerDevices"
            :key="peer.deviceId"
            variant="ink"
            compactTouch
            :loading="connectingPeerId === peer.deviceId"
            :disabled="saving || Boolean(connectingPeerId)"
            @click="connectPeerDevice(peer)"
          >
            {{ peer.primary ? `接力主工作区「${peer.name}」` : `接力「${peer.name}」` }}
          </actionButton>
        </div>
      </div>

      <inlineAlert v-if="mobileConnectionVersionWarning" :title="mobileConnectionVersionWarning" type="warning" showIcon />
      <inlineAlert v-if="error" :title="error" type="error" showIcon />
    </template>
    <template v-else>
      <template v-if="hostCapabilities.desktopAccount">
        <div class="settingSubTitle">账号接力</div>
        <div class="settingRow" aria-labelledby="primaryWorkspaceTitle">
          <div class="settingRowText">
            <div id="primaryWorkspaceTitle" class="settingRowTitle">设为主工作区</div>
            <div class="settingRowDesc">没有配对连接时，同账号的其他设备默认接力到本机。</div>
          </div>
          <div class="settingRowControl">
            <toggleSwitch
              :modelValue="relay?.primaryWorkspace ?? false"
              :loading="relaySaving"
              :disabled="!relay"
              aria-label="设为主工作区"
              @change="value => savePrimaryWorkspace(value)"
            />
          </div>
        </div>

        <div class="settingRow" aria-labelledby="primaryDirectoryTitle">
          <div class="settingRowText">
            <div id="primaryDirectoryTitle" class="settingRowTitle">主工作区目录</div>
            <div class="settingRowDesc">
              <template v-if="relay?.primaryDirectory">
                <code class="codeText" dir="ltr">{{ relay.primaryDirectory }}</code>
              </template>
              <template v-else>
                未指定，默认同步本机 Coda 会话与最近项目
              </template>
            </div>
          </div>
          <div class="settingRowControl">
            <actionButton variant="secondary" size="medium" compactTouch :loading="relaySaving || selecting" :disabled="!relay || busy" @click="choosePrimaryDirectory">
              <icon-folder-plus v-if="!(relaySaving || selecting)" :size="16" aria-hidden="true" />
              <span>{{ relay?.primaryDirectory ? "更换目录" : "选择目录" }}</span>
            </actionButton>
            <actionButton v-if="relay?.primaryDirectory" size="medium" compactTouch :disabled="relaySaving || busy" @click="clearPrimaryDirectory">清除</actionButton>
          </div>
        </div>

        <div class="settingRow" aria-labelledby="cloudRelayTitle">
          <div class="settingRowText">
            <div id="cloudRelayTitle" class="settingRowTitle">默认开启接力</div>
            <div class="settingRowDesc">
              {{ relay?.primaryWorkspace ? "主工作区会保持接力开启。" : "登录后自动开启，线上 Web、手机和同账号设备可接力访问本机。" }}
            </div>
            <div v-if="relay" class="settingRowDesc" aria-live="polite">{{ relayStateText }}</div>
          </div>
          <div class="settingRowControl">
            <toggleSwitch
              :modelValue="(relay?.autoStart || relay?.primaryWorkspace) ?? false"
              :loading="relaySaving"
              :disabled="!relay || relay.primaryWorkspace"
              aria-label="默认开启接力"
              @change="value => saveRelay(value)"
            />
          </div>
        </div>

        <div v-if="peerDevices.length || accountClients.length" class="settingRow" aria-labelledby="peerDevicesTitle">
          <div class="settingRowText">
            <div id="peerDevicesTitle" class="settingRowTitle">同账号设备</div>
            <div class="settingRowDesc">同一账号下的电脑、服务器与手机；电脑之间可一键接力。</div>
          </div>
          <div class="settingRowControl">
            <actionButton class="compactIconButton" variant="secondary" compactTouch :disabled="busy" @click="loadRelay">
              <icon-refresh :size="14" aria-hidden="true" />
              <span>刷新</span>
            </actionButton>
          </div>
        </div>
        <div v-for="peer in peerDevices" :key="`peer-${peer.deviceId}`" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">
              {{ peer.name }}
              <span v-if="peer.primary" class="settingTag">主工作区</span>
            </div>
            <div class="settingRowDesc">
              {{ peer.online ? "在线" : "离线" }} · v{{ peer.appVersion || "未知" }}{{ peer.lanAddresses?.length ? ` · 内网 ${peer.lanAddresses[0]}` : "" }}
              <template v-if="peer.primaryDirectory"> · 目录 <code class="codeText" dir="ltr">{{ peer.primaryDirectory }}</code></template>
            </div>
          </div>
          <div class="settingRowControl">
            <span class="settingTag">{{ peer.online ? "在线" : "离线" }}</span>
            <actionButton
              variant="ink"
              compactTouch
              :loading="connectingPeerId === peer.deviceId"
              :disabled="busy || !peer.online || Boolean(connectingPeerId)"
              @click="connectPeerDevice(peer)"
            >
              {{ peer.primary ? "同步主工作区" : "接力连接" }}
            </actionButton>
          </div>
        </div>
        <div v-for="client in accountClients" :key="`client-${client.id}`" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">{{ client.name }}</div>
            <div class="settingRowDesc">
              {{ client.platform === "mobile" ? "手机" : client.platform }} · v{{ client.appVersion || "未知" }} ·
              <template v-if="!client.online">离线（上次记录）</template>
              <template v-else-if="client.connectedDeviceId === relay?.deviceId && (client.transport === 'lan' || relay?.connected)">
                {{ client.transport === "lan" ? "正在接力本机（内网直连）" : "正在接力本机（云端中继）" }}
              </template>
              <template v-else-if="client.connectedDeviceName">
                上次连接 {{ client.connectedDeviceName }}
              </template>
              <template v-else>
                在线
              </template>
            </div>
          </div>
          <div class="settingRowControl">
            <span class="settingTag">{{ !client.online ? "离线" : client.connectedDeviceId === relay?.deviceId && (client.transport === 'lan' || relay?.connected) ? "接力中" : "在线" }}</span>
          </div>
        </div>
      </template>

      <template v-if="isDesktop">
        <div class="settingSubTitle">后台常驻</div>
        <div class="settingRow" aria-labelledby="autoStartTitle">
          <div class="settingRowText">
            <div id="autoStartTitle" class="settingRowTitle">开机自动启动</div>
            <div class="settingRowDesc">
              {{ startup?.supported === false ? "当前运行环境不支持开机自启。" : "登录系统后自动启动本机应用，便于跨端接力随时在线。" }}
            </div>
          </div>
          <div class="settingRowControl">
            <toggleSwitch
              :modelValue="startup?.autoStart ?? false"
              :loading="startupSaving"
              :disabled="!startup || !startup.supported"
              aria-label="开机自动启动"
              @change="value => saveStartup({ autoStart: value })"
            />
          </div>
        </div>

        <div class="settingRow" aria-labelledby="startHiddenTitle">
          <div class="settingRowText">
            <div id="startHiddenTitle" class="settingRowTitle">无窗启动（仅托盘）</div>
            <div class="settingRowDesc">启动时不自动弹出主窗口，只保留系统托盘图标；接力照常在线，可随时从托盘打开。</div>
          </div>
          <div class="settingRowControl">
            <toggleSwitch
              :modelValue="startup?.startHidden ?? false"
              :loading="startupSaving"
              :disabled="!startup"
              aria-label="无窗启动（仅托盘）"
              @change="value => saveStartup({ startHidden: value })"
            />
          </div>
        </div>
      </template>

      <template v-if="isDesktop && !isStandaloneApp">
        <div class="settingSubTitle">远程控制 · 基础</div>

        <inlineAlert
          v-if="rdSettings?.hostIdentityError"
          class="rdAlert"
          :title="rdSettings.hostIdentityError"
          type="error"
          showIcon
        />
        <inlineAlert
          v-if="rdSettings?.platformNote && rdSettings.platformNote !== rdSettings.hostIdentityError"
          class="rdAlert"
          :title="rdSettings.platformNote"
          :type="rdSettings.supported ? 'info' : 'warning'"
          showIcon
        />
        <inlineAlert v-if="rdError" class="rdAlert" :title="rdError" type="error" showIcon />

        <div v-if="rdSettings?.missingPermission" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">{{ rdSettings.missingPermission === "accessibility" ? "辅助功能" : "屏幕录制" }}</div>
            <div class="settingRowDesc">
              {{ rdSettings.missingPermission === "accessibility" ? "允许后，已获你授权的设备可以操作键盘和鼠标。仅查看无需此权限。" : "请在系统设置中添加并允许 Coda Bot。如系统提示，请退出并重新打开应用。" }}
            </div>
          </div>
          <div class="settingRowControl">
            <actionButton
              variant="secondary"
              compactTouch
              :disabled="rdBusy"
              @click="openPrivacyPane(rdSettings.missingPermission)"
            >打开系统设置</actionButton>
          </div>
        </div>

        <div class="settingRow" aria-labelledby="rdEnabledTitle">
          <div class="settingRowText">
            <div id="rdEnabledTitle" class="settingRowTitle">启用远程控制</div>
            <div class="settingRowDesc">
              {{ rdSettings?.supported === false ? "当前系统环境暂不支持作为远程控制宿主机。" : "默认关闭。开启后允许同账号接力设备查看或经授权控制本机桌面，每次新设备连接须经本机 6 位短码确认。" }}
            </div>
          </div>
          <div class="settingRowControl">
            <toggleSwitch
              :modelValue="rdSettings?.enabled ?? false"
              :loading="rdSaving"
              :disabled="!rdSettings || (!rdSettings.supported && !rdSettings.enabled) || rdBusy"
              aria-label="启用远程控制"
              @change="value => saveRdSettings({ enabled: value })"
            />
          </div>
        </div>

        <div v-if="rdSettings?.virtualDisplayAvailable || rdSettings?.allowVirtualDisplay" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">允许会话虚拟屏幕</div>
            <div class="settingRowDesc">允许已获控制权的设备在 Mac 上创建一块临时扩展屏。会话结束后移除。关闭此项会断开当前远控会话。</div>
          </div>
          <div class="settingRowControl">
            <toggleSwitch
              :modelValue="!!rdSettings.allowVirtualDisplay"
              :disabled="rdBusy || (!rdSettings.virtualDisplayAvailable && !rdSettings.allowVirtualDisplay)"
              aria-label="允许会话虚拟屏幕"
              @change="value => saveRdSettings({ allowVirtualDisplay: value })"
            />
          </div>
        </div>

        <div class="settingRow" aria-labelledby="rdPinTitle">
          <div class="settingRowText">
            <div id="rdPinTitle" class="settingRowTitle rdItemTitle">
              <span>无人值守访问密码</span>
              <span v-if="rdSettings?.unattendedPin?.hardLocked" class="selfReportedTag">已锁定（需本机解锁）</span>
              <span v-else-if="rdSettings?.unattendedPin?.locked" class="selfReportedTag">暂时锁定</span>
              <span v-else-if="rdSettings?.unattendedPin?.configured" class="settingTag">已启用</span>
              <span v-else class="settingTag">未设置</span>
            </div>
            <div class="settingRowDesc">
              设置 6–8 位数字密码后，已信任设备在无人值守时可直接验证密码进入远程控制（派生校验器仅存系统钥匙串）；连续输错 5 次锁定 15 分钟，累计输错 10 次须在此解锁或改回本机 6 位短码确认。
              <template v-if="rdSettings?.unattendedPin?.hardLocked">
                当前已累计输错 {{ rdSettings.unattendedPin.cumulativeFailures }} 次并停用无人值守，请点击右侧解锁或重设密码。
              </template>
              <template v-else-if="rdSettings?.unattendedPin?.locked && rdSettings.unattendedPin.lockedUntil">
                当前处于暂时锁定状态（预计至 {{ formatRdTimestamp(rdSettings.unattendedPin.lockedUntil) }} 解除）。
              </template>
              <template v-else-if="rdSettings?.unattendedPin?.configured && rdSettings.unattendedPin.cumulativeFailures > 0">
                近期已输错 {{ rdSettings.unattendedPin.consecutiveFailures }} 次（累计 {{ rdSettings.unattendedPin.cumulativeFailures }} / 10 次）。
              </template>
            </div>
          </div>
          <div class="settingRowControl rdManualGrid">
            <textInput
              v-model="rdPinInput"
              type="password"
              showPassword
              inputmode="numeric"
              :maxlength="8"
              class="manualInputWide"
              dir="ltr"
              :disabled="!rdSettings || !rdSettings.supported || rdBusy"
              :placeholder="rdSettings?.unattendedPin?.configured ? '输入新密码（6–8 位数字）' : '6–8 位数字密码'"
              aria-label="无人值守访问密码"
              @keydown.enter.prevent="saveRdPin"
            />
            <actionButton
              variant="ink"
              size="medium"
              compactTouch
              :loading="rdPinSaving"
              :disabled="!rdSettings || !rdSettings.supported || rdBusy || !isValidUnattendedPin(rdPinInput)"
              @click="saveRdPin"
            >
              保存密码
            </actionButton>
            <actionButton
              v-if="rdSettings?.unattendedPin?.locked || rdSettings?.unattendedPin?.hardLocked"
              variant="secondary"
              size="medium"
              compactTouch
              :disabled="rdBusy"
              @click="unlockRdPin"
            >
              解锁
            </actionButton>
            <actionButton
              v-if="rdSettings?.unattendedPin?.configured"
              variant="danger"
              size="medium"
              compactTouch
              :disabled="rdBusy"
              @click="clearRdPin"
            >
              关闭密码
            </actionButton>
          </div>
        </div>

        <div class="settingRow" aria-labelledby="rdTrustedDevicesTitle">
          <div class="settingRowText">
            <div id="rdTrustedDevicesTitle" class="settingRowTitle">已信任设备</div>
            <div class="settingRowDesc">
              {{ rdSettings?.trustedDevices.length ? "按查看端 DTLS 证书指纹绑定；设备名称为请求端自报，仅作辨认。" : "暂无已信任设备。" }}
            </div>
          </div>
          <div class="settingRowControl">
            <actionButton class="compactIconButton" variant="secondary" compactTouch :loading="rdLoading" :disabled="rdBusy" @click="loadRemoteDesktopSettings()">
              <icon-refresh v-if="!rdLoading" :size="14" aria-hidden="true" />
              <span>刷新</span>
            </actionButton>
          </div>
        </div>
        <div v-for="trusted in rdSettings?.trustedDevices ?? []" :key="trusted.id" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle rdItemTitle">
              <span>{{ trusted.selfReportedName || "未命名设备" }}</span>
              <span class="selfReportedTag">自报</span>
            </div>
            <div class="settingRowDesc">
              <tooltipHint :content="trusted.fingerprint" placement="top">
                <code class="codeText" dir="ltr">{{ formatFingerprintShort(trusted.fingerprint) }}</code>
              </tooltipHint>
              · 有效期至 {{ formatRdTimestamp(trusted.expiresAt) }}
              <template v-if="trusted.lastUsedAt"> · 最近使用 {{ formatRdTimestamp(trusted.lastUsedAt) }}</template>
            </div>
          </div>
          <div class="settingRowControl">
            <actionButton
              variant="danger"
              size="medium"
              compactTouch
              :disabled="rdBusy"
              @click="revokeRdTrustedDevice(trusted)"
            >
              <icon-trash :size="16" aria-hidden="true" />
              <span>撤销</span>
            </actionButton>
          </div>
        </div>

        <div class="settingSubTitle">自建服务器（可选）</div>

        <inlineAlert
          v-if="rdSettings?.selfHostedServer?.configured && rdSettings?.publicStunEnabled"
          class="rdAlert"
          type="info"
          showIcon
          title="已有自建服务器，可在下方「高级」中关闭公共 STUN 以免向第三方暴露公网 IP。"
        />

        <div class="settingRow" aria-labelledby="rdSelfHostedTitle">
          <div class="settingRowText">
            <div id="rdSelfHostedTitle" class="settingRowTitle rdItemTitle">
              <span>自建 TURN 连接串</span>
              <span v-if="rdSettings?.selfHostedServer?.configured" class="settingTag">
                {{ rdSettings.selfHostedServer.hasSecret ? "密钥已保存" : "缺少密钥" }}
              </span>
            </div>
            <div class="settingRowDesc">
              <template v-if="rdSettings?.selfHostedServer?.configured">
                当前服务器：<code class="codeText" dir="ltr">{{ rdSettings.selfHostedServer.host }}:{{ rdSettings.selfHostedServer.port }}</code>
                <template v-if="rdSettings.selfHostedServer.tlsPort">
                  · TLS <code class="codeText" dir="ltr">{{ rdSettings.selfHostedServer.tlsHost || rdSettings.selfHostedServer.host }}:{{ rdSettings.selfHostedServer.tlsPort }}</code>
                </template>
                （连接串与共享密钥仅存本机钥匙串）。
              </template>
              <template v-else>
                局域网或可打洞网络无需配置；跨网直连失败时自动回退自建 TURN（查看端零配置）。如何搭建见 <code class="codeText" dir="ltr">deploy/selfHostedTurn/readme.md</code>。
              </template>
            </div>
          </div>
          <div class="settingRowControl">
            <textInput
              v-model="rdTurnConnectionString"
              class="urlInput"
              dir="ltr"
              :disabled="!rdSettings || !rdSettings.supported || rdBusy || rdTurnTesting"
              placeholder="coda-turn://<共享密钥>@<公网IP>:3478"
              aria-label="自建 TURN 连接串"
            />
            <actionButton
              variant="ink"
              size="medium"
              compactTouch
              :loading="rdTurnSaving"
              :disabled="!rdSettings || !rdSettings.supported || rdBusy || rdTurnTesting || !rdTurnConnectionString.trim()"
              @click="saveTurnByConnectionString"
            >
              保存
            </actionButton>
            <actionButton
              variant="secondary"
              size="medium"
              compactTouch
              :loading="rdTurnTesting"
              :disabled="!rdSettings || !rdSettings.supported || rdBusy || (!rdTurnConnectionString.trim() && !rdSettings.selfHostedServer?.configured)"
              @click="runTurnConnectivityTest(false)"
            >
              测试
            </actionButton>
            <actionButton
              v-if="rdSettings?.selfHostedServer?.configured"
              variant="danger"
              size="medium"
              compactTouch
              :disabled="rdBusy || rdTurnTesting"
              @click="clearTurnConfig"
            >
              清除
            </actionButton>
          </div>
        </div>

        <div v-for="probe in rdTurnProbeResults" :key="`${probe.transport}-${probe.url}`" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle rdItemTitle">
              <span class="settingTag">{{ probe.transport.toUpperCase() }}</span>
              <span :class="['turnProbeOutcome', probe.outcome]">{{ formatTurnProbeOutcome(probe.outcome) }}</span>
            </div>
            <div class="settingRowDesc">
              <code class="codeText" dir="ltr">{{ probe.url }}</code> · {{ probe.message }}
            </div>
          </div>
        </div>

        <button
          type="button"
          class="settingRow settingActionRow"
          :aria-expanded="rdAdvancedOpen"
          @click="rdAdvancedOpen = !rdAdvancedOpen"
        >
          <div class="settingRowText">
            <div class="settingRowTitle">高级</div>
            <div class="settingRowDesc">公共 STUN 开关、选路策略、固定 UDP 端口、手动 TURN 参数与审计记录。</div>
          </div>
          <div class="settingRowControl">
            <icon-chevron-right class="chevronIcon" :class="{ expanded: rdAdvancedOpen }" :size="16" aria-hidden="true" />
          </div>
        </button>

        <template v-if="rdAdvancedOpen">
          <div class="settingRow" aria-labelledby="rdPublicStunTitle">
            <div class="settingRowText">
              <div id="rdPublicStunTitle" class="settingRowTitle">使用公共 STUN 服务器</div>
              <div class="settingRowDesc">
                使用公共 STUN（如 <code class="codeText" dir="ltr">stun.cloudflare.com:3478</code>）会向该服务暴露本机公网 IP；关闭后仅使用局域网候选与自建服务器。
              </div>
            </div>
            <div class="settingRowControl">
              <toggleSwitch
                :modelValue="rdSettings?.publicStunEnabled ?? true"
                :loading="rdSaving"
                :disabled="!rdSettings || !rdSettings.supported || rdBusy"
                aria-label="使用公共 STUN 服务器"
                @change="value => saveRdSettings({ publicStunEnabled: value })"
              />
            </div>
          </div>

          <div class="settingRow" aria-labelledby="rdRoutePolicyTitle">
            <div class="settingRowText">
              <div id="rdRoutePolicyTitle" class="settingRowTitle">选路策略</div>
              <div class="settingRowDesc">自动优先尝试局域网与直连，5 秒未通或失败时申请自建中转；「仅中转」隐藏直连地址。</div>
            </div>
            <div class="settingRowControl">
              <segmentedRadio
                :modelValue="rdSettings?.routePolicy ?? 'auto'"
                :options="routePolicyOptions"
                :disabled="!rdSettings || !rdSettings.supported || rdBusy"
                aria-label="选路策略"
                @change="value => saveRdSettings({ routePolicy: value })"
              />
            </div>
          </div>

          <div class="settingRow" aria-labelledby="rdFixedPortTitle">
            <div class="settingRowText">
              <div id="rdFixedPortTitle" class="settingRowTitle">固定 UDP 端口（可选）</div>
              <div class="settingRowDesc">仅调试或严格防火墙穿透时填写（1024–65535），留空则每次随机分配端口。</div>
            </div>
            <div class="settingRowControl">
              <numberInput
                v-model="rdFixedUdpPort"
                :min="1024"
                :max="65535"
                :precision="0"
                controlsPosition="right"
                :disabled="!rdSettings || !rdSettings.supported || rdBusy"
                aria-label="固定 UDP 端口"
              />
              <actionButton
                variant="secondary"
                size="medium"
                compactTouch
                :disabled="!rdSettings || !rdSettings.supported || rdBusy"
                @click="saveRdFixedUdpPort(rdFixedUdpPort)"
              >
                应用
              </actionButton>
              <actionButton
                v-if="rdSettings?.fixedUdpPort"
                variant="secondary"
                size="medium"
                compactTouch
                :disabled="rdBusy"
                @click="saveRdFixedUdpPort(null)"
              >
                改回随机
              </actionButton>
            </div>
          </div>

          <div class="settingRow" aria-labelledby="rdTrustDaysTitle">
            <div class="settingRowText">
              <div id="rdTrustDaysTitle" class="settingRowTitle">设备信任有效期（天）</div>
              <div class="settingRowDesc">在本机确认窗选择「允许并信任此设备」时的有效天数（1–365 天，默认 30 天）。</div>
            </div>
            <div class="settingRowControl">
              <numberInput
                v-model="rdTrustDays"
                :min="1"
                :max="365"
                :precision="0"
                controlsPosition="right"
                :disabled="!rdSettings || !rdSettings.supported || rdBusy"
                aria-label="设备信任有效期（天）"
                @change="value => saveRdTrustDays(value)"
              />
            </div>
          </div>

          <div class="settingRow" aria-labelledby="rdIdentityTitle">
            <div class="settingRowText">
              <div id="rdIdentityTitle" class="settingRowTitle">本机身份指纹</div>
              <div class="settingRowDesc">
                <template v-if="rdSettings?.hostFingerprint">
                  <tooltipHint :content="rdSettings.hostFingerprint" placement="top">
                    <code class="codeText" dir="ltr">{{ formatFingerprintShort(rdSettings.hostFingerprint) }}</code>
                  </tooltipHint>
                </template>
                <template v-else>
                  尚未生成，启用远程控制或首次建连时自动创建。
                </template>
              </div>
            </div>
            <div class="settingRowControl">
              <actionButton
                v-if="rdSettings?.hostFingerprint"
                size="medium"
                compactTouch
                :disabled="rdBusy"
                @click="copyConnectionInfo(rdSettings.hostFingerprint)"
              >
                复制
              </actionButton>
              <actionButton
                variant="danger"
                size="medium"
                compactTouch
                :loading="rdRotating"
                :disabled="!rdSettings || rdBusy"
                @click="rotateRdHostIdentity"
              >
                <icon-rotate-clockwise v-if="!rdRotating" :size="16" aria-hidden="true" />
                <span>重置宿主机证书</span>
              </actionButton>
            </div>
          </div>

          <div class="settingRow" aria-labelledby="rdManualTurnTitle">
            <div class="settingRowText">
              <div id="rdManualTurnTitle" class="settingRowTitle">分别填写自建 TURN 参数</div>
              <div class="settingRowDesc">适用于未使用一键脚本连接串时手动填写主机、端口与共享密钥（密钥留空则沿用已保存值）。</div>
            </div>
            <div class="settingRowControl rdManualGrid">
              <textInput
                v-model="rdManualTurn.host"
                class="manualInputWide"
                dir="ltr"
                :disabled="!rdSettings || !rdSettings.supported || rdBusy || rdTurnTesting"
                placeholder="公网 IP 或域名"
                aria-label="TURN 主机"
              />
              <numberInput
                v-model="rdManualTurn.port"
                :min="1"
                :max="65535"
                :precision="0"
                controlsPosition="right"
                :disabled="!rdSettings || !rdSettings.supported || rdBusy || rdTurnTesting"
                aria-label="TURN 端口"
              />
              <textInput
                v-model="rdManualTurn.tlsHost"
                class="manualInputWide"
                dir="ltr"
                :disabled="!rdSettings || !rdSettings.supported || rdBusy || rdTurnTesting"
                placeholder="TLS 域名（可选）"
                aria-label="TURN TLS 主机"
              />
              <numberInput
                v-model="rdManualTurn.tlsPort"
                :min="1"
                :max="65535"
                :precision="0"
                controlsPosition="right"
                :disabled="!rdSettings || !rdSettings.supported || rdBusy || rdTurnTesting"
                aria-label="TURN TLS 端口"
              />
              <toggleSwitch
                :modelValue="rdManualTurn.tcpEnabled"
                :disabled="!rdSettings || !rdSettings.supported || rdBusy || rdTurnTesting"
                aria-label="启用 TCP TURN"
                @change="value => (rdManualTurn.tcpEnabled = value)"
              />
              <textInput
                v-model="rdManualTurn.secret"
                type="password"
                class="manualInputWide"
                dir="ltr"
                :disabled="!rdSettings || !rdSettings.supported || rdBusy || rdTurnTesting"
                :placeholder="rdSettings?.selfHostedServer?.hasSecret ? '已保存（留空保留）' : '64 位十六进制密钥'"
                aria-label="TURN 共享密钥"
              />
              <actionButton
                variant="ink"
                size="medium"
                compactTouch
                :loading="rdTurnSaving"
                :disabled="!rdSettings || !rdSettings.supported || rdBusy || rdTurnTesting || !rdManualTurn.host.trim()"
                @click="saveManualTurnSettings"
              >
                保存手动配置
              </actionButton>
              <actionButton
                variant="secondary"
                size="medium"
                compactTouch
                :loading="rdTurnTesting"
                :disabled="!rdSettings || !rdSettings.supported || rdBusy || !rdManualTurn.host.trim()"
                @click="runTurnConnectivityTest(true)"
              >
                测试手动输入
              </actionButton>
            </div>
          </div>

          <div class="settingRow" aria-labelledby="rdAuditTitle">
            <div class="settingRowText">
              <div id="rdAuditTitle" class="settingRowTitle">会话审计记录</div>
              <div class="settingRowDesc">
                仅记录连接时间、路径、模式与证书指纹，不记录画面与键入内容。{{ rdAuditList.length ? "" : "暂无会话记录。" }}
              </div>
            </div>
            <div class="settingRowControl">
              <actionButton
                v-if="rdAuditList.length"
                variant="danger"
                size="medium"
                compactTouch
                :loading="rdClearingAudit"
                :disabled="rdBusy"
                @click="clearRdAudit"
              >
                <icon-trash v-if="!rdClearingAudit" :size="16" aria-hidden="true" />
                <span>清除记录</span>
              </actionButton>
            </div>
          </div>
          <div v-for="entry in rdAuditList" :key="entry.id" class="settingRow">
            <div class="settingRowText">
              <div class="settingRowTitle rdItemTitle">
                <span>{{ entry.selfReportedDeviceName || "未命名设备" }}</span>
                <span class="selfReportedTag">自报</span>
                <span class="settingTag">{{ formatRdOutcome(entry.outcome) }}</span>
              </div>
              <div class="settingRowDesc">
                {{ formatRdTimestamp(entry.startedAt) }} · {{ formatSessionModeLabel(entry.mode) }} · {{ formatMediaPathLabel(entry.mediaPath) }}
                <template v-if="entry.relayBytes && entry.relayBytes > 0"> · 中转 {{ formatRelayBytesLabel(entry.relayBytes) }}</template>
                · 时长 {{ formatRdDuration(entry.durationMs) }}
              </div>
              <div class="settingRowDesc">
                指纹：
                <tooltipHint :content="entry.viewerFingerprint" placement="top">
                  <code class="codeText" dir="ltr">{{ formatFingerprintShort(entry.viewerFingerprint) }}</code>
                </tooltipHint>
              </div>
            </div>
          </div>
        </template>
      </template>

      <div v-if="hostCapabilities.desktopAccount || isDesktop" class="settingSubTitle">配对连接</div>

      <div v-if="mobileConnection.pairedConnection" class="settingRow" aria-label="已保存的配对连接">
        <div class="settingRowText">
          <div class="settingRowTitle">已保存的配对：{{ mobileConnection.pairedConnection.name }}</div>
          <div class="settingRowDesc">
            {{ mobileConnection.pairedConnection.isPublic ? "公网 HTTPS" : "同一 Wi-Fi" }}（<code dir="ltr">{{ mobileConnection.pairedConnection.url }}</code>）· 优先于账号接力，清除后改用账号接力。
          </div>
          <div v-if="mobileConnection.pairedConnection.shortFingerprint" class="settingRowDesc">
            证书核对码：<code dir="ltr">{{ mobileConnection.pairedConnection.shortFingerprint }}</code>
          </div>
        </div>
        <div class="settingRowControl">
          <actionButton variant="ink" compactTouch :loading="saving" :disabled="busy" @click="reconnectSavedDirect">
            恢复连接
          </actionButton>
          <actionButton class="compactIconButton" variant="danger" compactTouch :loading="saving" :disabled="busy" @click="clearSavedDirectRecord">
            <icon-trash v-if="!saving" :size="14" aria-hidden="true" />
            <span>清除配对记录</span>
          </actionButton>
        </div>
      </div>

      <div class="settingRow" aria-labelledby="deviceLinkTitle">
        <div class="settingRowText">
          <div id="deviceLinkTitle" class="settingRowTitle">允许其他设备配对连接</div>
          <div class="settingRowDesc">扫码或输入 12 位配对码，经同一 Wi-Fi 或公网 HTTPS 直连本机。</div>
        </div>
        <div class="settingRowControl">
          <toggleSwitch :modelValue="form.enabled" :disabled="busy || !status" aria-label="允许其他设备连接" @change="value => saveConfig(value)" />
        </div>
      </div>

      <template v-if="status?.enabled">
        <div class="settingSubTitle">连接新设备</div>
        <div class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">网络</div>
            <div class="settingRowDesc">{{ addressMode === 'lan' ? '在局域网内直接配对。' : '经反向代理或公网 HTTPS 地址配对。' }}</div>
          </div>
          <div class="settingRowControl">
            <segmentedRadio v-model="addressMode" :options="addressModeOptions" :disabled="busy || !status" aria-label="连接方式" />
          </div>
        </div>
        <div v-if="addressMode === 'public'" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">公网 HTTPS 地址</div>
            <div class="settingRowDesc">转发到互联端口 {{ form.port }}，保存后生成配对码。</div>
          </div>
          <div class="settingRowControl">
            <textInput v-model="form.publicUrl" class="urlInput" dir="ltr" :disabled="busy || !status" placeholder="https://coda.example.com" aria-label="公网 HTTPS 地址" />
            <actionButton variant="ink" size="medium" compactTouch :loading="saving" :disabled="busy || !status || form.publicUrl.trim() === status.publicUrl" @click="saveConfig()">保存地址</actionButton>
          </div>
        </div>
        <div class="settingRow" aria-labelledby="pairingTitle">
          <div class="settingRowText">
            <div id="pairingTitle" class="settingRowTitle">配对码</div>
            <div class="settingRowDesc">{{ addressMode === 'lan' ? '在同一 Wi-Fi 下扫码或输入配对码。' : '扫码或输入配对码。' }}</div>
            <div v-if="generating" class="settingRowDesc" role="status">正在准备二维码…</div>
          </div>
          <div class="settingRowControl">
            <actionButton variant="secondary" size="medium" compactTouch :loading="generating" :disabled="busy || !pairingUrl" @click="generatePairing">
              <icon-qrcode v-if="!generating" :size="16" aria-hidden="true" />
              <span>{{ pairing ? "刷新二维码" : pairedSuccessfully ? "连接另一个设备" : "生成二维码" }}</span>
            </actionButton>
          </div>
          <div v-if="pairing" class="pairingBody">
            <div class="pairingCode">
              <qrCode :value="pairing.qrCode" :size="160" />
            </div>
            <div v-if="pairing.manualCode" class="manualList">
              <div class="manualItem">
                <div class="settingRowText">
                  <div class="settingRowDesc">连接地址</div>
                  <code class="codeText" dir="ltr">{{ pairing.url }}</code>
                </div>
                <actionButton size="medium" compactTouch aria-label="复制地址" @click="copyConnectionInfo(pairing.url)">复制</actionButton>
              </div>
              <div class="manualItem">
                <div class="settingRowText">
                  <div class="settingRowDesc">12 位配对码</div>
                  <code class="manualCode" dir="ltr">{{ formattedManualCode }}</code>
                </div>
                <actionButton size="medium" compactTouch aria-label="复制配对码" @click="copyConnectionInfo(formattedManualCode)">复制</actionButton>
              </div>
              <div v-if="pairing.shortFingerprint" class="manualItem">
                <div class="settingRowText">
                  <div class="settingRowDesc">证书核对码（应与对方显示一致）</div>
                  <code class="codeText" dir="ltr">{{ pairing.shortFingerprint }}</code>
                </div>
                <actionButton size="medium" compactTouch aria-label="复制证书核对码" @click="copyConnectionInfo(pairing.shortFingerprint)">复制</actionButton>
              </div>
            </div>
          </div>
        </div>
        <inlineAlert v-if="!pairing && !generating && pairingNotice" :title="pairingNotice" :type="pairedSuccessfully && pairedDevice?.online ? 'success' : 'info'" showIcon />
        <inlineAlert v-else-if="!pairing && !generating && !pairingUrl" :title="addressMode === 'lan' ? '未找到可用的 Wi-Fi 地址，请检查网络或在高级选项中切换连接方式。' : '请在高级选项中填写公网地址。'" type="warning" showIcon />

        <div class="settingSubTitle">已连接设备</div>
        <div class="settingRow" aria-labelledby="linkedDevicesTitle">
          <div class="settingRowText">
            <div id="linkedDevicesTitle" class="settingRowTitle">设备连接状态</div>
            <div v-if="!status.devices.length" class="settingRowDesc">等待设备连接</div>
          </div>
          <div class="settingRowControl">
            <actionButton variant="secondary" size="medium" compactTouch :disabled="busy" aria-label="刷新设备连接状态" @click="loadStatus(false, true)">
              <icon-refresh :size="16" aria-hidden="true" />
              <span>刷新</span>
            </actionButton>
          </div>
        </div>
        <div v-for="device in status.devices" :key="device.id" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">{{ device.name }}</div>
            <div v-if="device.online && getDeviceVersionWarning(status.appVersion, device.appVersion)" class="settingRowDesc warningText" role="alert">
              {{ getDeviceVersionWarning(status.appVersion, device.appVersion) }}
            </div>
          </div>
          <div class="settingRowControl">
            <span class="settingTag">{{ device.online ? "已连接" : "离线" }}</span>
            <actionButton variant="danger" size="medium" compactTouch :disabled="busy" @click="revokeDevice(device.id)">
              <icon-trash :size="16" aria-hidden="true" />
              <span>撤销</span>
            </actionButton>
          </div>
        </div>
      </template>

      <inlineAlert v-if="error" :title="error" type="error" showIcon />
      <div v-if="!status && !loading" class="settingRow">
        <div class="settingRowControl">
          <actionButton variant="secondary" size="medium" compactTouch @click="loadStatus()">
            <icon-refresh :size="16" aria-hidden="true" />
            <span>重新加载</span>
          </actionButton>
        </div>
      </div>

      <div
        class="settingRow clickable"
        role="button"
        tabindex="0"
        :aria-expanded="advancedOpen"
        @click="advancedOpen = !advancedOpen"
        @keydown.enter.prevent="advancedOpen = !advancedOpen"
        @keydown.space.prevent="advancedOpen = !advancedOpen">
        <div class="settingRowText">
          <div class="settingRowTitle">高级选项</div>
        </div>
        <div class="settingRowControl">
          <icon-chevron-right class="chevronIcon" :class="{ expanded: advancedOpen }" :size="14" aria-hidden="true" />
        </div>
      </div>

      <template v-if="advancedOpen">
        <div class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">连接方式</div>
          </div>
          <div class="settingRowControl">
            <segmentedRadio v-model="addressMode" :options="addressModeOptions" :disabled="busy || !status" aria-label="连接方式" />
          </div>
        </div>

        <div v-if="addressMode === 'lan'" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">电脑地址</div>
          </div>
          <div class="settingRowControl">
            <selectBox
              v-if="(status?.addresses.length ?? 0) > 1"
              :modelValue="selectedAddress"
              class="addressSelect"
              :disabled="busy || !status"
              aria-label="局域网地址"
              @update:modelValue="value => (selectedAddress = String(value))">
              <selectOption v-for="address in status?.addresses ?? []" :key="address" :label="address" :value="address" />
            </selectBox>
            <code v-else class="codeText" dir="ltr">{{ selectedAddress || "未找到可用地址" }}</code>
          </div>
        </div>

        <div v-if="addressMode === 'public'" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">公网 HTTPS 地址</div>
            <div class="settingRowDesc">需转发到下方互联端口并保留请求路径。</div>
          </div>
          <div class="settingRowControl">
            <textInput v-model="form.publicUrl" class="urlInput" dir="ltr" :disabled="busy || !status" placeholder="https://coda.example.com" aria-label="公网 HTTPS 地址" />
          </div>
        </div>

        <div class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">互联端口</div>
          </div>
          <div class="settingRowControl">
            <numberInput v-model="form.port" :min="1" :max="65535" :precision="0" controlsPosition="right" :disabled="busy || !status" aria-label="互联端口" />
          </div>
        </div>

        <div class="settingRow" aria-labelledby="sharedDirectoriesTitle">
          <div class="settingRowText">
            <div id="sharedDirectoriesTitle" class="settingRowTitle">共享工作目录</div>
            <div class="settingRowDesc">连接设备可访问这些目录及服务器自带工作区。</div>
          </div>
          <div class="settingRowControl">
            <actionButton variant="secondary" size="medium" compactTouch :disabled="busy || !status" @click="addDirectory">
              <icon-folder-plus :size="16" aria-hidden="true" />
              <span>添加目录</span>
            </actionButton>
          </div>
          <div v-if="form.directories.length" class="directoryList">
            <span v-for="directory in form.directories" :key="directory" class="directoryChip" :title="directory">
              <span class="directoryPath" dir="ltr">{{ directory }}</span>
              <button
                v-if="!busy"
                type="button"
                class="directoryRemove"
                :aria-label="`移除目录 ${directory}`"
                @click="removeDirectory(directory)">
                <icon-x :size="14" aria-hidden="true" />
              </button>
            </span>
          </div>
        </div>

        <div class="settingRow">
          <div class="settingRowControl">
            <actionButton variant="ink" size="medium" compactTouch :loading="saving" :disabled="busy || !status || !dirty" @click="saveConfig()">保存修改</actionButton>
          </div>
        </div>
      </template>

      <workspacePicker ref="directoryPicker" hideTrigger />
    </template>
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { locale, msg, translate, type MessageDescriptor } from "@coda/i18n/vue";
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import actionButton from "@/components/ui/actionButton.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import loadingMask from "@/components/ui/loadingMask.vue";
import numberInput from "@/components/ui/numberInput.vue";
import segmentedRadio, { type SegmentedRadioOption } from "@/components/ui/segmentedRadio.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import tooltipHint from "@/components/ui/tooltipHint.vue";
import qrCode from "@/components/qrCode.vue";
import { IconChevronRight, IconFolderPlus, IconQrcode, IconRefresh, IconRotateClockwise, IconScreenShare, IconTrash, IconX } from "@tabler/icons-vue";
import { useWorkspaceStore } from "@/stores/workspace";
import workspacePicker from "@/components/workspacePicker.vue";
import { writeClipboardText } from "@/lib/clipboard";
import {
  changeDeviceConnection,
  deviceHubEnabled,
  fetchAccountDevices,
  getDeviceVersionWarning,
  mobileConnection,
  mobileConnectionLabel,
  mobileConnectionVersionWarning,
  type AccountRelayClient,
  type AccountRelayDevice,
} from "@/lib/mobile";
import { isStandaloneApp } from "@/lib/appProduct";
import { isDesktop, isRemoteConnection } from "@/lib/platform";
import { hostCapabilities } from "@/lib/host";
import { patchLocalSettings } from "@/stores/settings";
import {
  clearRemoteDesktopAudit,
  fetchRemoteDesktopSettings,
  formatFingerprintShort,
  formatMediaPathLabel,
  formatRelayBytesLabel,
  formatSessionModeLabel,
  getApiErrorMessage,
  openRemoteDesktopPrivacy,
  revokeTrustedDevice,
  rotateHostIdentity,
  saveRemoteDesktopPin,
  saveRemoteDesktopTurn,
  testRemoteDesktopTurn,
  updateRemoteDesktopSettings,
  type RemoteDesktopSettingsPatch,
  type RemoteDesktopSettingsView,
  type RoutePolicy,
  type TrustedDevice,
} from "@/components/remoteDesktop/remoteDesktopApi";
import { isValidUnattendedPin } from "@/components/remoteDesktop/pinCrypto";
import {
  probeAllTurnTransports,
  type TurnProbeOutcome,
  type TurnTransportProbeResult,
} from "@/components/remoteDesktop/turnConnectivityTest";
import {
  applyHostSettingsView,
  hostEventsRevision,
  openRemoteDesktopViewer,
} from "@/components/remoteDesktop/remoteDesktopState";

type LinkStatus = { enabled: boolean; hubEnabled?: boolean; initialized: boolean; pairingAvailable: boolean; lastPairedDeviceId?: string; deviceId?: string; port: number; addresses: string[]; publicUrl: string; fingerprint?: string; shortFingerprint?: string; directories: string[]; appVersion?: string; devices: { id: string; name: string; online: boolean; lastSeen?: number; appVersion?: string }[] };
type Pairing = { qrCode: string; manualCode: string; url: string; fingerprint?: string; shortFingerprint?: string };
type ApiResponse<T> = { code: number; data: T; message?: string };

const props = withDefaults(defineProps<{ visible?: boolean }>(), { visible: true });
const workspaceStore = useWorkspaceStore();
const headers = { "x-coda-mobile-link": "1" };
const status = ref<LinkStatus>();
const form = reactive({ enabled: false, port: 43123, publicUrl: "", directories: [] as string[] });
const directoryPicker = ref<InstanceType<typeof workspacePicker>>();
const addressModeOptions: readonly SegmentedRadioOption<"lan" | "public">[] = [
  { value: "lan", label: "同一 Wi-Fi" },
  { value: "public", label: "公网连接" },
];
const addressMode = ref<"lan" | "public">("lan");
const selectedAddress = ref("");
const advancedOpen = ref(false);
const pairing = ref<Pairing>();
const formattedManualCode = computed(() => (pairing.value?.manualCode ?? "").replace(/(\d{4})(?=\d)/g, "$1 "));
const pairingMessage = ref<string | MessageDescriptor>("");
const pairedSuccessfully = ref(false);
const pairingFinished = ref(false);
const pairedDevice = computed(() => {
  const pairedId = status.value?.lastPairedDeviceId;
  if (pairedId) return status.value?.devices.find(device => device.id === pairedId);
  return status.value?.devices.find(device => !pairingDeviceIds.has(device.id));
});
const pairingNotice = computed(() => {
  if (!pairedSuccessfully.value) return translate(pairingMessage.value);
  if (pairedDevice.value?.online) return translate("设备已连接");
  return pairedDevice.value?.lastSeen !== undefined ? translate("设备连接已断开") : translate("配对成功，等待设备连接");
});
const error = ref("");
const loading = ref(false);
const saving = ref(false);
const generating = ref(false);
const revoking = ref(false);
const selecting = ref(false);
const busy = computed(() => loading.value || saving.value || generating.value || revoking.value || selecting.value);
const pairingUrl = computed(() => addressMode.value === "public" ? status.value?.publicUrl ?? "" : selectedAddress.value);
const dirty = computed(() => !!status.value && (!status.value.initialized || form.enabled !== (status.value.hubEnabled ?? status.value.enabled) || form.port !== status.value.port
  || form.publicUrl.trim() !== status.value.publicUrl || JSON.stringify(form.directories) !== JSON.stringify(status.value.directories)));
let readController: AbortController | undefined;
let pairingController: AbortController | undefined;
let autoPairingUrl = "";
let pairingDeviceIds = new Set<string>();
let polling = false;
let timer: ReturnType<typeof setInterval> | undefined;

// 云端接力与同账号主工作区设置。
type RelayStatus = {
  autoStart: boolean;
  primaryWorkspace: boolean;
  primaryDirectory: string;
  lanAddresses: string[];
  enabled: boolean;
  connected: boolean;
  deviceId: string;
  deviceName: string;
  error: string;
  latencyMs: number | null;
  clients?: { id: string; name: string; platform: string; appVersion: string; channel: "lan" | "cloud"; lastSeenAt: number }[];
};
const desktopHeaders = { "x-coda-desktop": "1", "x-coda-workspace": "1" };

type StartupStatus = {
  supported: boolean;
  autoStart: boolean;
  startHidden: boolean;
};
const startup = ref<StartupStatus>();
const startupSaving = ref(false);

async function loadStartup() {
  if (!isDesktop || isRemoteConnection) return;
  try {
    const { data } = await axios.get<ApiResponse<StartupStatus>>("/api/desktop/startup", { headers: desktopHeaders });
    if (data.code !== 200 || !data.data) return;
    startup.value = data.data;
    patchLocalSettings({
      deviceLink: {
        autoStart: data.data.autoStart,
        startHidden: data.data.startHidden,
      },
    });
  } catch {}
}

async function saveStartup(patch: { autoStart?: boolean; startHidden?: boolean }) {
  if (!isDesktop || isRemoteConnection || startupSaving.value) return;
  startupSaving.value = true;
  try {
    const { data } = await axios.post<ApiResponse<StartupStatus>>("/api/desktop/startup", patch, { headers: desktopHeaders });
    if (data.code !== 200 || !data.data) throw new Error(data.message || "保存后台常驻设置失败");
    startup.value = data.data;
    patchLocalSettings({
      deviceLink: {
        autoStart: data.data.autoStart,
        startHidden: data.data.startHidden,
      },
    });
  } catch (cause) {
    toast.error(errorMessage(cause));
  } finally {
    startupSaving.value = false;
  }
}

const relay = ref<RelayStatus>();
const relaySaving = ref(false);
const peerDevices = ref<AccountRelayDevice[]>([]);
const accountClients = ref<AccountRelayClient[]>([]);
const connectingPeerId = ref("");
const onlinePeerDevices = computed(() => peerDevices.value.filter(item => item.online));
const relayStateText = computed(() => {
  const value = relay.value;
  if (!value) return "";
  const lanHint = value.lanAddresses?.length ? ` · 内网接力地址 ${value.lanAddresses[0]}` : "";
  if (!value.connected) return value.error ? `未连接接力服务：${value.error}${lanHint}` : `正在连接接力服务…${lanHint}`;
  const latency = value.latencyMs === null ? "" : ` · 往返 ${value.latencyMs} 毫秒`;
  if (!value.enabled) return `已连接，接力未开启（${value.deviceName}）${latency}${lanHint}`;
  return `接力已开启（${value.deviceName}）${latency}${lanHint}`;
});
let relayTimer: ReturnType<typeof setInterval> | undefined;

async function loadRelay() {
  if (!hostCapabilities.desktopAccount) return;
  const [relayRes, devicesRes] = await Promise.allSettled([
    isRemoteConnection ? Promise.reject(new Error("remote")) : axios.get<ApiResponse<RelayStatus>>("/api/desktop/relay/status", { headers: desktopHeaders }),
    fetchAccountDevices(),
  ]);
  if (relayRes.status === "fulfilled") relay.value = relayRes.value.data.data;
  if (devicesRes.status === "fulfilled") {
    peerDevices.value = devicesRes.value.devices.filter(
      item => !(mobileConnection.value.kind === "relay" && mobileConnection.value.deviceId === item.deviceId),
    );
    accountClients.value = devicesRes.value.clients ?? [];
  }
}

async function updateRelayConfig(patch: { autoStart?: boolean; primaryWorkspace?: boolean; primaryDirectory?: string }) {
  relaySaving.value = true;
  try {
    relay.value = (await axios.post<ApiResponse<RelayStatus>>("/api/desktop/relay/config", patch, { headers: desktopHeaders })).data.data;
  } catch (cause) {
    toast.error(errorMessage(cause));
  } finally {
    relaySaving.value = false;
  }
}

async function saveRelay(autoStart: boolean) {
  await updateRelayConfig({ autoStart });
}

async function savePrimaryWorkspace(primaryWorkspace: boolean) {
  const defaultDir = primaryWorkspace && !relay.value?.primaryDirectory && workspaceStore.project?.directory
    ? workspaceStore.project.directory
    : undefined;
  await updateRelayConfig({
    primaryWorkspace,
    ...(defaultDir ? { primaryDirectory: defaultDir } : {}),
  });
}

async function choosePrimaryDirectory() {
  if (busy.value || relaySaving.value) return;
  selecting.value = true;
  try {
    const directory = await directoryPicker.value?.chooseDirectory();
    if (directory) await updateRelayConfig({ primaryDirectory: directory, primaryWorkspace: true });
  } finally {
    selecting.value = false;
  }
}

async function clearPrimaryDirectory() {
  await updateRelayConfig({ primaryDirectory: "" });
}

async function connectPeerDevice(peer: AccountRelayDevice) {
  if (connectingPeerId.value || busy.value) return;
  connectingPeerId.value = peer.deviceId;
  try {
    await changeDeviceConnection("connect", { deviceId: peer.deviceId });
  } catch (cause) {
    connectingPeerId.value = "";
    toast.error(errorMessage(cause));
  }
}

onMounted(() => {
  void loadRelay().catch(() => {});
  if (hostCapabilities.desktopAccount) relayTimer = setInterval(() => { void loadRelay().catch(() => {}); }, 5000);
});
onBeforeUnmount(() => clearInterval(relayTimer));

function errorMessage(cause: unknown) {
  return axios.isAxiosError<{ message?: string }>(cause) ? cause.response?.data?.message || cause.message : cause instanceof Error ? cause.message : "操作失败，请重试";
}

async function copyConnectionInfo(value: string) {
  try {
    await writeClipboardText(value);
    toast.success("已复制");
  } catch {
    toast.error("复制失败，请手动选择并复制");
  }
}

async function disconnectRemote(clearSavedDirect = false) {
  if (saving.value) return;
  saving.value = true;
  error.value = "";
  try {
    await changeDeviceConnection("disconnect", clearSavedDirect ? { clearSavedDirect: true } : undefined);
  } catch (cause) {
    error.value = errorMessage(cause);
    saving.value = false;
  }
}

async function reconnectSavedDirect() {
  if (saving.value) return;
  saving.value = true;
  error.value = "";
  try {
    await changeDeviceConnection("connect", { useSavedDirect: true });
  } catch (cause) {
    error.value = errorMessage(cause);
    toast.error(error.value);
    saving.value = false;
  }
}

async function clearSavedDirectRecord() {
  if (saving.value) return;
  saving.value = true;
  error.value = "";
  try {
    await axios.post("/api/connection/disconnect", { clearSavedDirect: true }, { headers: { "x-coda-workspace": "1" } });
    mobileConnection.value = { ...mobileConnection.value, pairedConnection: null };
    toast.success("已清除配对记录，登录后默认使用账号接力");
  } catch (cause) {
    error.value = errorMessage(cause);
    toast.error(error.value);
  } finally {
    saving.value = false;
  }
}

async function loadStatus(resetForm = true, quiet = false) {
  if (isRemoteConnection) return;
  if (quiet && (busy.value || polling || !props.visible || document.hidden)) return;
  readController?.abort();
  const request = new AbortController();
  readController = request;
  polling = quiet;
  if (!quiet) {
    loading.value = true;
    error.value = "";
  }
  try {
    const { data } = await axios.get<ApiResponse<LinkStatus>>("/api/mobileLink/status", { headers, signal: request.signal, timeout: 8000 });
    if (request.signal.aborted) return;
    if (data.code !== 200) throw new Error(data.message || "读取互联状态失败");
    const preserveForm = quiet || !resetForm && dirty.value;
    const hasPairedMatch = (next: LinkStatus) => Boolean(
      (next.lastPairedDeviceId && next.devices.some(device => device.id === next.lastPairedDeviceId)) ||
      next.devices.some(device => !pairingDeviceIds.has(device.id)),
    );
    if (pairing.value && !data.data.pairingAvailable) {
      pairedSuccessfully.value = hasPairedMatch(data.data);
      pairingMessage.value = pairedSuccessfully.value ? "" : msg`二维码已更新，请重新生成。`;
      pairingFinished.value = true;
      pairing.value = undefined;
    }
    if (pairedSuccessfully.value && !hasPairedMatch(data.data)) {
      pairedSuccessfully.value = false;
      pairingMessage.value = msg`设备授权已撤销，可重新生成二维码。`;
    }
    status.value = data.data;
    deviceHubEnabled.value = data.data.hubEnabled ?? data.data.enabled;
    if (!preserveForm) {
      Object.assign(form, {
        enabled: data.data.hubEnabled ?? data.data.enabled, port: data.data.port, publicUrl: data.data.publicUrl,
        directories: data.data.initialized === false ? [...new Set(workspaceStore.projectList.map(project => project.directory))] : [...data.data.directories],
      });
      if (data.data.publicUrl && !data.data.addresses.length) {
        addressMode.value = "public";
      }
    }
    if (!data.data.addresses.includes(selectedAddress.value)) selectedAddress.value = data.data.addresses[0] ?? "";
    if (!data.data.enabled) pairing.value = undefined;
    if (!quiet && !pairing.value && !pairingFinished.value) autoPairingUrl = "";
    return true;
  } catch (cause) {
    if (!request.signal.aborted) {
      if (!quiet) error.value = errorMessage(cause);
      else if (status.value) status.value = { ...status.value, devices: status.value.devices.map(device => ({ ...device, online: false })) };
    }
  } finally {
    if (readController === request) {
      loading.value = false;
      polling = false;
    }
  }
}

async function saveConfig(enabled = form.enabled) {
  if (isRemoteConnection || busy.value || !status.value) return;
  form.enabled = enabled;
  saving.value = true;
  error.value = "";
  try {
    if (!Number.isInteger(form.port) || form.port < 1 || form.port > 65535) throw new Error("请输入 1–65535 之间的端口");
    const { data } = await axios.put<ApiResponse<LinkStatus>>("/api/mobileLink/config", { ...form, publicUrl: form.publicUrl.trim() }, { headers });
    if (data.code !== 200) throw new Error(data.message || "保存配置失败");
    deviceHubEnabled.value = data.data.hubEnabled ?? data.data.enabled;
    pairing.value = undefined;
    pairingMessage.value = "";
    pairedSuccessfully.value = pairingFinished.value = false;
    autoPairingUrl = "";
    if (await loadStatus()) toast.success("互联配置已保存");
  } catch (cause) {
    form.enabled = status.value.hubEnabled ?? status.value.enabled;
    error.value = errorMessage(cause);
  } finally {
    saving.value = false;
  }
}

async function addDirectory() {
  if (busy.value) return;
  selecting.value = true;
  try {
    const directory = await directoryPicker.value?.chooseDirectory();
    if (directory && !form.directories.includes(directory)) form.directories.push(directory);
  } finally {
    selecting.value = false;
  }
}

function removeDirectory(directory: string) {
  if (!busy.value) form.directories = form.directories.filter(item => item !== directory);
}

async function generatePairing() {
  if (busy.value || !props.visible || !status.value?.enabled || !pairingUrl.value) return;
  const url = pairingUrl.value;
  if (polling) readController?.abort();
  autoPairingUrl = url;
  const request = new AbortController();
  pairingController = request;
  generating.value = true;
  pairing.value = undefined;
  pairingMessage.value = "";
  pairedSuccessfully.value = pairingFinished.value = false;
  error.value = "";
  try {
    const { data } = await axios.post<ApiResponse<Pairing>>("/api/mobileLink/pairing", { url }, { headers, signal: request.signal });
    if (request.signal.aborted || !props.visible || url !== pairingUrl.value) return;
    if (data.code !== 200) throw new Error(data.message || "生成二维码失败");
    pairing.value = data.data;
    pairingDeviceIds = new Set(status.value.devices.map(device => device.id));
  } catch (cause) {
    if (!request.signal.aborted) error.value = errorMessage(cause);
  } finally {
    if (pairingController === request) generating.value = false;
  }
}

async function revokeDevice(id: string) {
  if (busy.value) return;
  revoking.value = true;
  error.value = "";
  try {
    await confirmDialog.confirm("撤销后，这个设备将无法继续访问当前 Coda Bot。", "撤销设备授权", { confirmButtonText: "撤销授权", cancelButtonText: "取消", type: "warning" });
    const { data } = await axios.post<ApiResponse<unknown>>("/api/mobileLink/revoke", { id }, { headers });
    if (data.code !== 200) throw new Error(data.message || "撤销授权失败");
    await loadStatus(false);
  } catch (cause) {
    if (cause !== "cancel" && cause !== "close") error.value = errorMessage(cause);
  } finally {
    revoking.value = false;
  }
}

// 远程控制设置（仅 Coda Bot 本机桌面生效；独立 App 不加载）
const routePolicyOptions: readonly SegmentedRadioOption<RoutePolicy>[] = [
  { value: "auto", label: "自动" },
  { value: "directOnly", label: "仅直连" },
  { value: "relayOnly", label: "仅中转" },
];
const rdSettings = ref<RemoteDesktopSettingsView>();
const rdTrustDays = ref(30);
const rdFixedUdpPort = ref<number | undefined>(undefined);
const rdAdvancedOpen = ref(false);
const rdTurnConnectionString = ref("");
const rdTurnSaving = ref(false);
const rdTurnTesting = ref(false);
const rdPinInput = ref("");
const rdPinSaving = ref(false);
const rdTurnProbeResults = ref<TurnTransportProbeResult[]>([]);
const rdManualTurn = reactive({
  host: "",
  port: 3478,
  tlsHost: "",
  tlsPort: undefined as number | undefined,
  tcpEnabled: true,
  secret: "",
});
const rdLoading = ref(false);
const rdSaving = ref(false);
const rdRotating = ref(false);
const rdRevoking = ref(false);
const rdClearingAudit = ref(false);
const rdError = ref("");
const rdBusy = computed(
  () =>
    rdLoading.value ||
    rdSaving.value ||
    rdTurnSaving.value ||
    rdPinSaving.value ||
    rdRotating.value ||
    rdRevoking.value ||
    rdClearingAudit.value,
);
const rdAuditList = computed(() => [...(rdSettings.value?.audit ?? [])].sort((a, b) => b.startedAt - a.startedAt));
let rdController: AbortController | undefined;

function syncTurnFormFromSettings(view: RemoteDesktopSettingsView) {
  rdTrustDays.value = view.trustDays || 30;
  rdFixedUdpPort.value = view.fixedUdpPort ?? undefined;
  const srv = view.selfHostedServer;
  if (srv?.configured) {
    rdManualTurn.host = srv.host ?? "";
    rdManualTurn.port = srv.port ?? 3478;
    rdManualTurn.tlsHost = srv.tlsHost ?? "";
    rdManualTurn.tlsPort = srv.tlsPort ?? undefined;
    rdManualTurn.tcpEnabled = srv.tcpEnabled ?? true;
  } else {
    rdManualTurn.host = "";
    rdManualTurn.port = 3478;
    rdManualTurn.tlsHost = "";
    rdManualTurn.tlsPort = undefined;
    rdManualTurn.tcpEnabled = true;
  }
  rdManualTurn.secret = "";
}

function openCurrentRelayRemoteDesktop() {
  if (isStandaloneApp || mobileConnection.value.kind !== "relay") return;
  openRemoteDesktopViewer({
    hostKey: mobileConnection.value.deviceId || mobileConnection.value.url || "relayHost",
    hostName: mobileConnection.value.name || "宿主机桌面",
  });
}

async function loadRemoteDesktopSettings(quiet = false, permissionsOnly = false) {
  if (!isDesktop || isRemoteConnection || isStandaloneApp) return;
  rdController?.abort();
  const request = new AbortController();
  rdController = request;
  if (!quiet) {
    rdLoading.value = true;
    rdError.value = "";
  }
  try {
    const view = await fetchRemoteDesktopSettings(request.signal, permissionsOnly || !quiet);
    if (request.signal.aborted) return;
    if (permissionsOnly && rdSettings.value) {
      // 从系统设置返回时只更新能力，保留正在编辑的端口、信任天数和中转配置。
      rdSettings.value.supported = view.supported;
      rdSettings.value.capabilities = view.capabilities;
      rdSettings.value.platformNote = view.platformNote;
      rdSettings.value.missingPermission = view.missingPermission;
      return;
    }
    rdSettings.value = view;
    syncTurnFormFromSettings(view);
    applyHostSettingsView(view);
  } catch (cause) {
    if (!request.signal.aborted && !quiet) {
      rdError.value = getApiErrorMessage(cause, "读取远程控制设置失败");
    }
  } finally {
    if (rdController === request) rdLoading.value = false;
  }
}

async function openPrivacyPane(pane: "screenRecording" | "accessibility") {
  if (!isDesktop || isRemoteConnection || isStandaloneApp || rdBusy.value) return;
  try {
    await openRemoteDesktopPrivacy(pane);
  } catch (cause) {
    toast.error(getApiErrorMessage(cause, "无法打开系统设置，请在「隐私与安全性」中手动授权"));
  }
}

function refreshMacPermissions() {
  if (props.visible && rdSettings.value?.capabilities.platform === "macos" && !rdBusy.value) {
    void loadRemoteDesktopSettings(true, true);
  }
}

async function saveRdSettings(patch: RemoteDesktopSettingsPatch) {
  if (!isDesktop || isRemoteConnection || isStandaloneApp || rdBusy.value) return;
  rdSaving.value = true;
  rdError.value = "";
  try {
    const updated = await updateRemoteDesktopSettings(patch);
    rdSettings.value = updated;
    syncTurnFormFromSettings(updated);
    applyHostSettingsView(updated);
  } catch (cause) {
    rdError.value = getApiErrorMessage(cause, "保存远程控制设置失败");
    toast.error(rdError.value);
    if (rdSettings.value) syncTurnFormFromSettings(rdSettings.value);
  } finally {
    rdSaving.value = false;
  }
}

async function saveRdTrustDays(value: number | undefined) {
  if (rdBusy.value) {
    rdTrustDays.value = rdSettings.value?.trustDays ?? 30;
    return;
  }
  if (typeof value !== "number" || !Number.isInteger(value) || value < 1 || value > 365) {
    rdTrustDays.value = rdSettings.value?.trustDays ?? 30;
    return;
  }
  if (rdSettings.value && value === rdSettings.value.trustDays) return;
  await saveRdSettings({ trustDays: value });
}

async function saveRdPin() {
  const pin = rdPinInput.value.trim();
  if (!isValidUnattendedPin(pin) || rdBusy.value) return;
  rdPinSaving.value = true;
  rdError.value = "";
  try {
    const updated = await saveRemoteDesktopPin({ pin });
    rdPinInput.value = "";
    rdSettings.value = updated;
    syncTurnFormFromSettings(updated);
    applyHostSettingsView(updated);
    toast.success("已保存无人值守访问密码（校验派生值已存入系统钥匙串）");
  } catch (cause) {
    rdError.value = getApiErrorMessage(cause, "保存无人值守访问密码失败");
    toast.error(rdError.value);
  } finally {
    rdPinSaving.value = false;
  }
}

async function unlockRdPin() {
  if (rdBusy.value) return;
  rdPinSaving.value = true;
  rdError.value = "";
  try {
    const updated = await saveRemoteDesktopPin({ unlock: true });
    rdSettings.value = updated;
    syncTurnFormFromSettings(updated);
    applyHostSettingsView(updated);
    toast.success("已解除无人值守访问密码锁定");
  } catch (cause) {
    rdError.value = getApiErrorMessage(cause, "解锁无人值守访问密码失败");
    toast.error(rdError.value);
  } finally {
    rdPinSaving.value = false;
  }
}

async function clearRdPin() {
  if (rdBusy.value) return;
  try {
    await confirmDialog.confirm(
      "关闭无人值守访问密码后，已信任设备发起远程控制将恢复为仅限查看，或须经过本机 6 位短码确认。",
      "关闭无人值守访问密码",
      { confirmButtonText: "确认关闭", cancelButtonText: "取消", type: "warning", confirmVariant: "danger" },
    );
  } catch {
    return;
  }
  rdPinSaving.value = true;
  rdError.value = "";
  try {
    const updated = await saveRemoteDesktopPin({ clear: true });
    rdPinInput.value = "";
    rdSettings.value = updated;
    syncTurnFormFromSettings(updated);
    applyHostSettingsView(updated);
    toast.success("已关闭无人值守访问密码");
  } catch (cause) {
    rdError.value = getApiErrorMessage(cause, "关闭无人值守访问密码失败");
    toast.error(rdError.value);
  } finally {
    rdPinSaving.value = false;
  }
}

async function saveRdFixedUdpPort(port: number | undefined | null) {
  if (rdBusy.value) return;
  if (port !== null && port !== undefined) {
    if (!Number.isInteger(port) || port < 1024 || port > 65535) {
      toast.warning("固定 UDP 端口须在 1024–65535 之间");
      return;
    }
  }
  const normalized = port ?? null;
  if ((rdSettings.value?.fixedUdpPort ?? null) === normalized) return;
  if (normalized === null) {
    await saveRdSettings({ clearFixedUdpPort: true });
  } else {
    await saveRdSettings({ fixedUdpPort: normalized });
  }
}

async function saveTurnByConnectionString() {
  const conn = rdTurnConnectionString.value.trim();
  if (!conn || rdBusy.value || rdTurnTesting.value) return;
  rdTurnSaving.value = true;
  rdError.value = "";
  try {
    const updated = await saveRemoteDesktopTurn({ connectionString: conn });
    rdSettings.value = updated;
    syncTurnFormFromSettings(updated);
    rdTurnConnectionString.value = "";
    rdTurnProbeResults.value = [];
    applyHostSettingsView(updated);
    toast.success("已保存自建 TURN 服务器配置（共享密钥已存入系统钥匙串）");
  } catch (cause) {
    rdError.value = getApiErrorMessage(cause, "保存自建 TURN 连接串失败");
    toast.error(rdError.value);
  } finally {
    rdTurnSaving.value = false;
  }
}

async function saveManualTurnSettings() {
  const host = rdManualTurn.host.trim();
  if (!host || rdBusy.value || rdTurnTesting.value) return;
  rdTurnSaving.value = true;
  rdError.value = "";
  try {
    const updated = await saveRemoteDesktopTurn({
      host,
      port: rdManualTurn.port || 3478,
      tlsHost: rdManualTurn.tlsHost.trim() || undefined,
      tlsPort: rdManualTurn.tlsPort || undefined,
      tcpEnabled: rdManualTurn.tcpEnabled,
      secret: rdManualTurn.secret.trim() || undefined,
    });
    rdSettings.value = updated;
    syncTurnFormFromSettings(updated);
    rdTurnProbeResults.value = [];
    applyHostSettingsView(updated);
    toast.success("已保存手动自建 TURN 配置");
  } catch (cause) {
    rdError.value = getApiErrorMessage(cause, "保存手动自建 TURN 配置失败");
    toast.error(rdError.value);
  } finally {
    rdTurnSaving.value = false;
  }
}

async function clearTurnConfig() {
  if (rdBusy.value || rdTurnTesting.value) return;
  try {
    await confirmDialog.confirm(
      "确定清除自建 TURN 服务器配置并从系统钥匙串删除共享密钥吗？",
      "清除自建服务器",
      { confirmButtonText: "确认清除", cancelButtonText: "取消", type: "warning", confirmVariant: "danger" },
    );
  } catch {
    return;
  }
  rdTurnSaving.value = true;
  rdError.value = "";
  try {
    const updated = await saveRemoteDesktopTurn({ clear: true });
    rdSettings.value = updated;
    syncTurnFormFromSettings(updated);
    rdTurnConnectionString.value = "";
    rdTurnProbeResults.value = [];
    applyHostSettingsView(updated);
    toast.success("已清除自建 TURN 服务器配置");
  } catch (cause) {
    rdError.value = getApiErrorMessage(cause, "清除自建 TURN 配置失败");
    toast.error(rdError.value);
  } finally {
    rdTurnSaving.value = false;
  }
}

async function runTurnConnectivityTest(fromManualForm: boolean) {
  if (rdBusy.value || rdTurnTesting.value) return;
  rdTurnTesting.value = true;
  rdTurnProbeResults.value = [];
  rdError.value = "";
  try {
    const conn = rdTurnConnectionString.value.trim();
    const payload = fromManualForm
      ? {
          host: rdManualTurn.host.trim(),
          port: rdManualTurn.port || 3478,
          tlsHost: rdManualTurn.tlsHost.trim() || undefined,
          tlsPort: rdManualTurn.tlsPort || undefined,
          tcpEnabled: rdManualTurn.tcpEnabled,
          secret: rdManualTurn.secret.trim() || undefined,
        }
      : conn
        ? { connectionString: conn }
        : {};
    const testCreds = await testRemoteDesktopTurn(payload);
    const results = await probeAllTurnTransports({
      udpUrl: testCreds.udpUrl,
      tcpUrl: testCreds.tcpUrl,
      tlsUrl: testCreds.tlsUrl,
      username: testCreds.username,
      credential: testCreds.credential,
    });
    rdTurnProbeResults.value = results;
    if (results.some(r => r.outcome === "ok")) {
      toast.success("自建 TURN 连通性测试已完成");
    } else if (results.length > 0) {
      toast.warning("自建 TURN 连通性测试未通过，请按提示排查");
    }
  } catch (cause) {
    rdError.value = getApiErrorMessage(cause, "自建 TURN 连通性测试失败");
    toast.error(rdError.value);
  } finally {
    rdTurnTesting.value = false;
  }
}

function formatTurnProbeOutcome(outcome: TurnProbeOutcome): string {
  if (outcome === "ok") return "可用";
  if (outcome === "authFailed") return "密钥不对";
  if (outcome === "privateRelayIp") return "缺公网映射";
  if (outcome === "skipped") return "已跳过";
  return "连不上";
}

async function rotateRdHostIdentity() {
  if (rdBusy.value) return;
  try {
    await confirmDialog.confirm(
      "重置宿主机证书后，当前进行中的远程查看会话将立即断开，所有查看端都必须重新经本机 6 位短码确认后才能再次连接。",
      "重置宿主机证书",
      { confirmButtonText: "确认重置", cancelButtonText: "取消", type: "warning", confirmVariant: "danger" },
    );
  } catch {
    return;
  }
  rdRotating.value = true;
  rdError.value = "";
  try {
    const updated = await rotateHostIdentity();
    if (updated) {
      rdSettings.value = updated;
      rdTrustDays.value = updated.trustDays || 30;
      applyHostSettingsView(updated);
    } else {
      await loadRemoteDesktopSettings();
    }
    toast.success("已重置宿主机证书");
  } catch (cause) {
    rdError.value = getApiErrorMessage(cause, "重置宿主机证书失败");
    toast.error(rdError.value);
  } finally {
    rdRotating.value = false;
  }
}

async function revokeRdTrustedDevice(device: TrustedDevice) {
  if (rdBusy.value) return;
  try {
    await confirmDialog.confirm(
      `撤销后，「${device.selfReportedName || "未命名设备"}」下次连接将需要重新经本机 6 位短码确认。`,
      "撤销设备信任",
      { confirmButtonText: "撤销信任", cancelButtonText: "取消", type: "warning", confirmVariant: "danger" },
    );
  } catch {
    return;
  }
  rdRevoking.value = true;
  rdError.value = "";
  try {
    await revokeTrustedDevice(device.id);
    await loadRemoteDesktopSettings(true);
    toast.success("已撤销设备信任");
  } catch (cause) {
    rdError.value = getApiErrorMessage(cause, "撤销设备信任失败");
    toast.error(rdError.value);
  } finally {
    rdRevoking.value = false;
  }
}

async function clearRdAudit() {
  if (rdBusy.value) return;
  try {
    await confirmDialog.confirm(
      "确定清除本机全部远程控制会话审计记录吗？清除后无法恢复。",
      "清除会话审计记录",
      { confirmButtonText: "清除记录", cancelButtonText: "取消", type: "warning", confirmVariant: "danger" },
    );
  } catch {
    return;
  }
  rdClearingAudit.value = true;
  rdError.value = "";
  try {
    await clearRemoteDesktopAudit();
    await loadRemoteDesktopSettings(true);
    toast.success("已清除会话审计记录");
  } catch (cause) {
    rdError.value = getApiErrorMessage(cause, "清除会话审计记录失败");
    toast.error(rdError.value);
  } finally {
    rdClearingAudit.value = false;
  }
}

function formatRdTimestamp(ts: number | null | undefined): string {
  if (!ts || !Number.isFinite(ts)) return "—";
  return new Date(ts).toLocaleString(locale.value, { hour12: false });
}

function formatRdDuration(ms: number | null | undefined): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms) || ms < 0) return "—";
  const totalSec = Math.round(ms / 1000);
  if (totalSec < 60) return `${totalSec} 秒`;
  const min = Math.floor(totalSec / 60);
  const sec = totalSec % 60;
  if (min < 60) return sec > 0 ? `${min} 分 ${sec} 秒` : `${min} 分钟`;
  const hour = Math.floor(min / 60);
  const remMin = min % 60;
  return remMin > 0 ? `${hour} 小时 ${remMin} 分` : `${hour} 小时`;
}

function formatRdOutcome(outcome: string): string {
  const map: Record<string, string> = {
    pending: "等待确认",
    approved: "已允许",
    approved_trusted: "已自动允许（已信任）",
    approved_and_trusted: "已允许并信任",
    approved_trust_save_failed: "已允许（保存信任失败）",
    connected: "进行中",
    rejected: "已拒绝",
    timeout: "确认超时",
    host_rejected: "宿主机已拒绝",
    host_disconnected: "宿主机断开",
    viewer_closed: "查看端断开",
    viewer_cancelled: "查看端取消",
    host_disabled: "宿主机已关闭远控",
    identity_rotated: "宿主机证书已重置",
    host_identity_unavailable: "宿主机证书不可用",
    host_identity_changed: "宿主机证书已变化",
    host_shutdown: "宿主机已退出",
    fingerprint_mismatch: "指纹校验失败",
    host_fingerprint_mismatch: "宿主机指纹校验失败",
    pin_soft_locked: "密码连续输错暂锁",
    pin_hard_locked: "密码累计输错硬锁",
    pin_locked: "密码锁定拦截",
    pin_rejected: "密码验证未通过",
    pin_auth_timeout: "密码验证超时",
    pin_mismatch: "密码校验不匹配",
    worker_spawn_failed: "媒体进程启动失败",
    worker_crashed: "媒体进程异常退出",
    worker_exited: "媒体进程已退出",
    worker_closed: "媒体进程已关闭",
    worker_error: "媒体进程出错",
    ice_disconnected_timeout: "网络连接中断超时",
    rtp_send_failed: "媒体发送失败",
    capture_failed: "屏幕采集失败",
    capture_internal_error: "屏幕采集异常中止",
    encode_failed: "视频编码失败",
    connect_timeout: "连接建立超时",
    peer_closed: "对端连接已关闭",
    offer_rejected: "协商被拒绝",
    replaced_by_new_session: "已被新会话接管",
    shutdown: "宿主机退出",
    active: "进行中",
    completed: "已结束",
    closed: "已结束",
    disconnected: "已断开",
    hostDisconnected: "宿主机断开",
    viewerDisconnected: "查看端断开",
    expired: "确认超时",
    replaced: "已被新会话接管",
    failed: "连接失败",
    error: "异常中断",
  };
  return map[outcome] ?? outcome;
}

watch(hostEventsRevision, () => {
  if (props.visible && isDesktop && !isRemoteConnection && !isStandaloneApp && !rdBusy.value) {
    void loadRemoteDesktopSettings(true);
  }
});

watch(pairingUrl, () => {
  pairing.value = undefined;
  pairingMessage.value = "";
  pairedSuccessfully.value = pairingFinished.value = false;
  autoPairingUrl = "";
});
watch(() => props.visible, visible => {
  clearInterval(timer);
  readController?.abort();
  rdController?.abort();
  pairingController?.abort();
  pairingController = undefined;
  generating.value = false;
  loading.value = polling = false;
  pairing.value = undefined;
  pairingMessage.value = "";
  pairedSuccessfully.value = pairingFinished.value = false;
  autoPairingUrl = "";
  if (!visible || isRemoteConnection) return;
  addressMode.value = "lan";
  selectedAddress.value = "";
  void loadStartup();
  void loadRemoteDesktopSettings();
  void loadStatus();
  updatePolling();
}, { immediate: true });
watch([() => props.visible, () => status.value?.enabled, pairingUrl, pairing, busy], () => {
  if (props.visible && status.value?.enabled && pairingUrl.value && !pairing.value && !pairingFinished.value && !busy.value && autoPairingUrl !== pairingUrl.value) {
    void generatePairing();
  }
});

function updatePolling() {
  clearInterval(timer);
  if (props.visible && !isRemoteConnection && !document.hidden) timer = setInterval(() => { void loadStatus(false, true); }, 3000);
}

function visibilityChanged() {
  updatePolling();
  if (!document.hidden) void loadStatus(false, true);
}

onMounted(() => {
  document.addEventListener("visibilitychange", visibilityChanged);
  window.addEventListener("focus", refreshMacPermissions);
});
onBeforeUnmount(() => {
  readController?.abort();
  rdController?.abort();
  pairingController?.abort();
  clearInterval(timer);
  document.removeEventListener("visibilitychange", visibilityChanged);
  window.removeEventListener("focus", refreshMacPermissions);
});
</script>

<style lang="scss" scoped>
.deviceLink {
  position: relative;
  display: flex;
  flex-direction: column;
  min-width: 0;

  .compactIconButton {
    gap: var(--uiSpace4);
  }

  .rdAlert {
    margin-bottom: var(--uiSpace8);
  }

  .rdItemTitle {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace6);
  }

  .selfReportedTag {
    display: inline-flex;
    align-items: center;
    padding: 0 var(--uiSpace6);
    border-radius: var(--uiRadiusFull);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    line-height: var(--uiLineCaption);
    white-space: nowrap;
  }

  .codeText {
    color: var(--uiTextSecondary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontMonoSize);
    line-height: var(--uiLineMono);
    overflow-wrap: anywhere;
    user-select: text;
  }

  .warningText {
    color: var(--uiWarningText);
  }

  .rdManualGrid {
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .manualInputWide {
    width: min(190px, 100%);
  }

  .turnProbeOutcome {
    font-size: var(--uiFontCaption);
    font-weight: 600;

    &.ok {
      color: var(--uiSuccessText);
    }

    &.authFailed,
    &.unreachable,
    &.privateRelayIp {
      color: var(--uiDangerText);
    }
  }

  .modeList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    margin: var(--uiSpace4) 0 0;
    padding-left: var(--uiSpace16);
  }

  .pairingBody {
    display: flex;
    flex-basis: 100%;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace16) var(--uiSpace24);
    min-width: 0;
    padding-top: var(--uiSpace4);

    .pairingCode {
      display: flex;
      flex-shrink: 0;
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgFixedWhite);
      box-shadow: none;

      :deep(svg) {
        display: block;
        width: 100%;
        height: auto;
      }
    }

    .manualList {
      display: flex;
      flex: 1 1 200px;
      flex-direction: column;
      gap: var(--uiSpace12);
      min-width: 0;

      .manualItem {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace12);
        min-width: 0;

        .manualCode {
          color: var(--uiTextPrimary);
          font-family: var(--uiFontMono);
          font-size: var(--uiFontTitle);
          font-weight: 600;
          line-height: var(--uiLineTitle);
          font-variant-numeric: tabular-nums;
          overflow-wrap: anywhere;
          user-select: text;
        }
      }
    }
  }

  .chevronIcon {
    color: var(--uiTextTertiary);
    transition: transform var(--uiDurationFast) var(--uiEaseStandard);

    &.expanded {
      transform: rotate(90deg);
    }
  }

  .addressSelect {
    width: min(220px, 100%);
  }

  .urlInput {
    width: min(260px, 100%);
  }

  .directoryList {
    display: flex;
    flex-basis: 100%;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
    min-width: 0;

    .directoryChip {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      max-width: 100%;
      padding: var(--uiSpace4) var(--uiSpace8);
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);

      .directoryPath {
        min-width: 0;
        overflow-wrap: anywhere;
      }

      .directoryRemove {
        display: inline-flex;
        flex-shrink: 0;
        align-items: center;
        justify-content: center;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextTertiary);
        cursor: pointer;

        &:hover {
          color: var(--uiTextPrimary);
        }

        &:focus-visible {
          outline: 0;
          background: var(--uiFillStrong);
          color: var(--uiTextPrimary);
        }
      }
    }
  }
}
</style>
