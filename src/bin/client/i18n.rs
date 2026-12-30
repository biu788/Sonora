//! Only translate application strings. Nicknames, chat text and user-defined labels
//! bypass this module. Keep protocol messages unchanged until the display boundary.
pub(super) use sonora::Language;

thread_local! {
    static ACTIVE: std::cell::Cell<Language> = const { std::cell::Cell::new(Language::Chinese) };
}

pub(super) fn apply(language: Language) {
    ACTIVE.set(language);
    gpui_component::set_locale(if english() { "en" } else { "zh-CN" });
}

pub(super) fn english() -> bool {
    ACTIVE.get() == Language::English
}

pub(super) fn tr(text: &str) -> &str {
    if english() { translate(text) } else { text }
}

fn translate(text: &str) -> &str {
    match text {
        "连接" => "Connect",
        "断开" => "Leave",
        "取消" | "取消连接" => "Cancel",
        "闭麦" => "Mute",
        "已闭麦" => "Muted",
        "静音" => "Deafen",
        "已静音" => "Deafened",
        "收藏" | "保存" => "Save",
        "已收藏" => "Saved",
        "书签" => "Bookmarks",
        "设置" => "Settings",
        "已连接" | "在线" | "在线成员" => "Online",
        "连接中" => "Connecting",
        "未连接" => "Offline",
        "本地麦克风测试" => "Mic test",
        "等候中" => "Waiting",
        "服务器书签" => "Server bookmarks",
        "暂无书签" => "No bookmarks yet",
        "连接到服务器" => "Connect to a server",
        "服务器地址" => "Server address",
        "昵称" | "修改昵称" | "输入昵称" => "Nickname",
        "服务器密码（已保存）" => "Password (saved)",
        "服务器密码" => "Server password",
        "服务器密码错误，请重新输入" => "Incorrect server password. Try again.",
        "管理员连接" => "Admin login",
        "已填写密钥" => "Key entered",
        "已记住密钥" => "Key saved",
        "忘记密钥" => "Forget key",
        "管理密钥" => "Admin key",
        "信息" => "Info",
        "等候区" => "Waiting area",
        "服务器信息" => "Server info",
        "频道信息" => "Channel info",
        "成员信息" => "Member info",
        "当前频道" => "Current",
        "加入频道" => "Join channel",
        "频道人数" => "Members",
        "音频编码" => "Audio codec",
        "上级频道" => "Parent",
        "频道密码" => "Channel password",
        "已设置" => "Set",
        "编辑频道" => "Edit channel",
        "创建子频道" => "New subchannel",
        "删除" => "Delete",
        "正在发言" => "Speaking",
        "网络状态" => "Network",
        "在线时长" => "Time online",
        "IP 地址" => "IP address",
        "已复制" => "Copied",
        "复制" => "Copy",
        "身份" => "Role",
        "服务器管理员" => "Server admin",
        "普通成员" => "Member",
        "取消屏蔽" => "Unblock",
        "已屏蔽语音" => "Voice blocked",
        "屏蔽语音" => "Block voice",
        "私聊" => "Chat",
        "移动" => "Move",
        "移出服务器" => "Kick",
        "地址" => "Address",
        "运行时长" => "Uptime",
        "频道数量" => "Channels",
        "编辑服务器" => "Edit server",
        "新建频道" | "创建频道" => "New channel",
        "服务器" => "Server",
        "发送" => "Send",
        "外观" => "Appearance",
        "浅色" => "Light",
        "深色" => "Dark",
        "窗口行为" => "Window",
        "关闭到托盘" => "Close to system tray",
        "头像缓存" => "Avatar cache",
        "清理缓存" => "Clear cache",
        "输入设备" => "Input",
        "输出设备" => "Output",
        "系统默认" => "System default",
        "作者" => "Author",
        "通信协议" => "Protocol",
        "传输加密" => "Encryption",
        "语音编码" => "Voice codec",
        "技术栈" => "Built with",
        "许可证" => "License",
        "源码" => "Source",
        "停止测试" => "Stop test",
        "测试麦克风" => "Test mic",
        "仅本地回听" => "Local only",
        "麦克风电平" => "Mic level",
        "发言方式" | "切换发言方式" => "Voice mode",
        "按键说话" => "Push to talk",
        "语音激活" => "Voice detect",
        "持续发言" => "Open mic",
        "全局发言键" => "Hotkey",
        "请按下按键 · Esc 取消" => "Press a key · Esc cancels",
        "激活阈值" => "Threshold",
        "服务器名称" => "Server name",
        "频道名称" => "Channel name",
        "人数上限" => "Max users",
        "人数上限（0 不限）" => "Limit (0 = no limit)",
        "服务器说明" => "Server description",
        "频道说明" => "Channel description",
        "入服密码（留空保持原密码）" | "服务器密码（留空保留原密码）" => {
            "Server password (blank keeps current)"
        }
        "入服密码（可选）" | "服务器密码（可选）" => "Server password (optional)",
        "频道密码（留空保持原密码）" => "Channel password (blank keeps current)",
        "频道密码（可选）" => "Channel password (optional)",
        "清除密码" => "Remove password",
        "频道码率 · kbps" => "Channel bitrate · kbps",
        "修改音量" => "Volume",
        "编辑" => "Edit",
        "删除书签" => "Delete bookmark",
        "展开频道" => "Expand",
        "折叠频道" => "Collapse",
        "删除频道" => "Delete channel",
        "我的头像" => "My avatar",
        "语音设置" => "Voice",
        "查看头像" => "View avatar",
        "发起私聊" => "Private chat",
        "移动到频道" => "Move to channel",
        "服务器头像" => "Server avatar",
        "新增书签" => "Add bookmark",
        "自动加入" => "Auto-join",
        "选用" => "Select",
        "成员头像" => "Member avatar",
        "编辑书签" => "Edit bookmark",
        "书签名称" => "Bookmark name",
        "清除已保存的密码" => "Forget saved password",
        "启动时自动加入" => "Connect on startup",
        "通用设置" => "General",
        "关于" => "About",
        "完成" => "Done",
        "验证中" => "Verifying",
        "确认" => "Confirm",
        "拖动调整位置，滚轮缩放" => "Drag to position, scroll to zoom",
        "重置" => "Reset",
        "正在处理头像…" => "Processing avatar…",
        "重新选择" => "Choose again",
        "保存头像" => "Save avatar",
        "确定删除这个头像？" => "Delete this avatar?",
        "PNG · JPG · WebP · GIF   /   最大 5 MB" => "PNG · JPG · WebP · GIF   /   Up to 5 MB",
        "删除头像" => "Delete avatar",
        "更换头像" => "Change avatar",
        "上传头像" => "Upload avatar",
        "选择头像" => "Choose avatar",
        "主机或 IP 地址，可带端口" => "Host or IP, optional port",
        "主机名或 IP 地址，默认端口 2303" => "Host or IP, default port 2303",
        "可选" => "Optional",
        "填写 server.json 中的 admin_key" => "Enter admin_key from server.json",
        "输入消息，按 Enter 发送" => "Type a message, Enter to send",
        "输入名称" => "Name",
        "输入说明（可选）" => "Description (optional)",
        "输入密码" => "Password",
        "鼠标中键" => "Middle mouse",
        "鼠标侧键 1" => "Mouse 4",
        "鼠标侧键 2" => "Mouse 5",
        "左 Shift" => "Left Shift",
        "右 Shift" => "Right Shift",
        "左 Ctrl" => "Left Ctrl",
        "右 Ctrl" => "Right Ctrl",
        "左 Alt" => "Left Alt",
        "右 Alt" => "Right Alt",
        "语言" => "Language",
        "丢包" => "Loss",
        "复制未确认消息" => "Copy unsent messages",
        "天" => "d",
        "人  ·  不限人数" => " · No limit",
        "已断开连接" => "Disconnected",
        "已取消连接" => "Connection cancelled",
        "发言键无效" => "Invalid push-to-talk key",
        "语音激活阈值无效" => "Invalid voice threshold",
        "身份 ID 无效" => "Invalid identity ID",
        "无法解密已保存的服务器密码，请重新输入或编辑书签" => {
            "Cannot read the saved password. Enter it again or edit the bookmark."
        }
        "无法解密此服务器的管理密钥，请重新输入或选择忘记密钥" => {
            "Cannot read the admin key. Enter it again or forget the saved key."
        }
        "书签名称需要 1–64 个字符" => "Use 1–64 characters for the bookmark name.",
        "请填写有效的主机名或 IP 地址，端口范围为 1–65535" => {
            "Enter a valid host or IP and a port between 1 and 65535."
        }
        "该地址已在书签中，请编辑已有书签" => {
            "This address is already bookmarked. Edit the existing bookmark."
        }
        "服务器密码无效，最多 256 字节" => {
            "Invalid server password. Maximum 256 bytes."
        }
        "服务器密码加密失败，未保存书签" => {
            "Could not encrypt the password. Bookmark not saved."
        }
        "找不到这条书签" => "Bookmark not found",
        "连接不可用，请稍后重试" => "Connection unavailable. Try again later.",
        "请填写服务器地址和 1–24 个字符的昵称" => {
            "Enter a server address and a nickname of 1–24 characters."
        }
        "服务器密码未能保存，请重新编辑书签" => {
            "Could not save the password. Edit the bookmark again."
        }
        "无法监听按键" => "Cannot monitor the voice hotkey",
        "发送失败，请重试" => "Send failed. Try again.",
        "人数上限应为非负整数" => "Enter a non-negative whole number.",
        "频道名需要 1–40 个字符" => "Use 1–40 characters for the channel name.",
        "频道说明不能超过 512 字节" => "Channel description must fit in 512 bytes.",
        "人数上限应为 1–256" => "Choose a member limit between 1 and 256.",
        "服务器名需要 1–64 个字符" => "Use 1–64 characters for the server name.",
        "服务器说明应为单行，最多 512 字节" => {
            "Use one line of up to 512 bytes for the server description."
        }
        "消息须为单行，最多 1000 字" => "Use a single line of up to 1,000 characters.",
        "未确认的消息过多，请先复制保留或稍后再试" => {
            "Too many pending messages. Copy them or try again later."
        }
        "管理密钥未能保存" => "Unable to save the admin key",
        "已进入等候区（服务器管理员），加入频道后可通话。" => {
            "Waiting area · Admin. Join a channel to talk."
        }
        "已进入等候区，加入频道后可通话。" => {
            "You are in the waiting area. Join a channel to talk."
        }
        "无法创建托盘图标，请取消关闭到托盘后退出" => {
            "Tray unavailable. Disable Close to system tray before exiting."
        }
        "聊天日志队列已满，部分消息未保存" => {
            "Chat log queue full. Some messages were not saved."
        }
        "聊天日志写入失败，请检查目录权限和磁盘空间" => {
            "Cannot write chat logs. Check permissions and free space."
        }
        "频道码率无效" => "Invalid channel bitrate",
        "服务器状态缺少当前成员" => "Missing member in server state",
        "服务器状态缺少当前频道" => "Missing channel in server state",
        "已离开服务器" => "Left the server",
        "服务器未返回初始成员信息" => "Missing initial member list",
        "服务器未确认管理员权限，请检查管理密钥" => {
            "Admin login failed. Check the admin key."
        }
        "地址无效" => "Invalid address",
        "没有证书" => "No certificate",
        "未知证书" => "Unknown certificate",
        "缺少证书" => "Missing certificate",
        "服务器证书已改变，已停止连接。请先与管理员核对指纹。" => {
            "Server certificate changed. Verify its fingerprint with the admin before reconnecting."
        }
        "服务器响应错误" => "Invalid server response",
        "连接超时，请检查服务器和 UDP 端口" => {
            "Connection timed out. Check the server and UDP port."
        }
        "重复的登录状态" => "Duplicate login state",
        "未找到麦克风" => "No microphone found",
        "未找到播放设备" => "No output device found",
        "所选设备已断开" => "Selected device disconnected",
        "成员音量无效" => "Invalid member volume",
        "屏蔽列表过长" => "Too many blocked members",
        "无效的丢包率" => "Invalid packet loss rate",
        "不支持的录音格式" => "Unsupported input format",
        "不支持的播放格式" => "Unsupported output format",
        "设备已断开" => "Device disconnected",
        "连接已关闭" => "Connection closed",
        "无效头像指纹" => "Invalid avatar fingerprint",
        "无本地缓存" => "No local cache",
        "已清理本地缓存" => "Cache cleared",
        "文件选择已取消" => "Selection cancelled",
        "清理中…" => "Clearing…",
        "请选择 5 MB 以内的图片" => "Choose an image up to 5 MB.",
        "无法识别图片格式" => "Unknown image format",
        "请选择 PNG、JPG、WebP 或 GIF" => "Choose a PNG, JPG, WebP or GIF image.",
        "头像尺寸无效" => "Invalid avatar dimensions",
        "图片为空" => "Empty image",
        "未找到图片帧" => "No image frames",
        "裁剪后的 GIF 仍超过 5 MB" => "Cropped GIF exceeds 5 MB.",
        "头像大小应在 5 MB 以内" => "Avatar must be at most 5 MB.",
        "请使用裁剪后的方形头像" => "Use a square cropped avatar.",
        "空白 GIF" => "Empty GIF",
        "动态头像请使用 GIF" => "Use GIF for animated avatars.",
        "无效的头像格式" => "Invalid avatar format",
        "无效路径" => "Invalid path",
        "头像校验失败" => "Avatar verification failed",
        "头像传输超时" => "Avatar transfer timed out",
        "仅管理员可编辑服务器头像" => "Only admins can change the server avatar.",
        "没有权限修改此头像" => "You cannot edit this avatar.",
        "成员已离线" | "用户已离线" => "Member offline",
        "无效的头像文件" => "Invalid avatar file",
        "保存头像失败" => "Unable to save avatar",
        "保存头像索引失败" => "Unable to save avatar index",
        "头像已更换" => "Avatar changed",
        "头像暂不可用" => "Avatar unavailable",
        "修改过于频繁，请稍后再试" => "Too many changes. Try again later.",
        "头像超过 5 MB 或传输中断" => "Avatar exceeds 5 MB or transfer interrupted.",
        "频道不存在" => "Channel not found",
        "只能对同级频道排序" => "Only sibling channels can be reordered.",
        "未知成员" => "Unknown member",
        "头像标识无效" => "Invalid avatar ID",
        "无效的成员加入事件" => "Invalid member join event",
        "频道状态不同步" => "Channel state out of sync",
        "无效的频道设置" => "Invalid channel settings",
        "无效消息长度" => "Invalid message size",
        "昵称应为 1–24 个字符" => "Use 1–24 characters for the nickname.",
        "昵称已被使用" => "Nickname already in use",
        "验证请求过多，请稍后再试" => "Too many attempts. Try again later.",
        "需要登录" => "Login required",
        "服务器已满" => "Server full",
        "ID 已用尽" => "No IDs available",
        "请先加入频道" => "Join a channel first.",
        "对方已离线" => "Recipient offline",
        "请等待该成员自行加入频道" => "Wait for this member to join a channel.",
        "密码频道需要成员自行加入" => "Members must join locked channels themselves.",
        "管理员已将你移出服务器" => "You were removed by an admin.",
        "此操作需要管理员权限" => "Admin privileges required.",
        "人数上限低于在线人数" => "Limit is below the number of connected members.",
        "密码无效" => "Invalid password",
        "人数上限低于当前频道人数" => "Limit is below the current channel population.",
        "频道密码无效" => "Invalid channel password",
        "频道已满" => "Channel full",
        "无法保存设置" => "Unable to save settings",
        "频道编号已用尽" => "No channel IDs available",
        "服务器名称或人数上限不合法 (1–256)" => {
            "Invalid server name or member limit (1–256)."
        }
        "频道数量不能超过 128" => "Maximum of 128 channels.",
        "频道密码表中存在空密码或无效频道" => "Invalid channel or empty password.",
        "频道配置错误" => "Invalid channel configuration",
        "频道 ID 重复" => "Duplicate channel ID",
        "同层频道重名" => "Channel name already in use at this level.",
        "上级频道不存在" => "Parent channel not found",
        "频道最多四层，不能循环嵌套" => "Channels allow four levels and no cycles.",
        _ => text,
    }
}

pub(super) fn message(text: &str) -> String {
    if !english() {
        return text.to_owned();
    }
    let literal = translate(text);
    if literal != text {
        return literal.to_owned();
    }
    if let Some(name) = text
        .strip_prefix("已加入「")
        .and_then(|s| s.strip_suffix("」频道"))
    {
        return format!("Joined channel “{name}”");
    }
    for (suffix, action) in [
        (" 已连接", "connected"),
        (" 已断开", "disconnected"),
        (" 返回了等候区", "returned to the waiting area"),
    ] {
        if let Some(nick) = text.strip_suffix(suffix) {
            return format!("{nick} {action}");
        }
    }
    for (part, action) in [(" 进入了 ", "joined"), (" 更名为 ", "is now")] {
        if let Some((nick, value)) = text.split_once(part) {
            return format!("{nick} {action} {value}");
        }
    }
    for (key, label) in [
        ("服务器密码", "server password"),
        ("管理密钥", "admin key"),
        ("频道密码", "channel password"),
    ] {
        if let Some(rest) = text.strip_prefix(key) {
            if let Some(left) = rest
                .strip_prefix("错误，还可尝试 ")
                .and_then(|s| s.strip_suffix(" 次"))
            {
                return format!("Incorrect {label}. Attempts left: {left}.");
            }
            if let Some((_, seconds)) = rest.split_once("请在 ")
                && let Some(seconds) = seconds.strip_suffix(" 秒后重试")
            {
                return format!("Too many attempts. Retry {label} in {seconds} s.");
            }
            if rest == "错误" {
                return format!("Incorrect {label}.");
            }
        }
    }
    if let Some(v) = text.strip_prefix("协议版本不匹配，请将客户端和服务器都升级到 Sonora v")
    {
        return format!("Protocol mismatch. Update both apps to Sonora v{v}.");
    }
    if let Some((id, _)) = text
        .strip_prefix("频道 #")
        .and_then(|s| s.split_once(" 码率无效"))
    {
        return format!("Channel #{id} has an invalid bitrate.");
    }
    let (body, suffix) = if let Some(s) = text.strip_suffix("，正在自动重试") {
        (s, ". Retrying automatically.")
    } else if let Some(s) = text.strip_suffix("，本次不覆盖原文件") {
        (s, ". Original file will not be overwritten.")
    } else {
        (text, "")
    };
    let mut body = std::borrow::Cow::Borrowed(body);
    for (zh, en) in [
        ("消息发送失败：", "Message rejected: "),
        ("无法保存设置：", "Save failed: "),
        (
            "成员或频道状态不同步，请重新连接：",
            "State out of sync. Reconnect: ",
        ),
        ("读取图片失败 · ", "Image error · "),
        ("清理失败 · ", "Clear failed · "),
        ("无法测试：", "Mic test failed: "),
        ("语音不可用：", "Voice unavailable: "),
        ("麦克风：", "Microphone: "),
        ("播放设备：", "Output: "),
        ("提示音播放失败：", "Sound effect error: "),
        ("录音设备异常：", "Input error: "),
        ("播放设备异常：", "Output error: "),
        ("配置文件格式错误 ", "Invalid configuration file "),
    ] {
        if body.contains(zh) {
            body = std::borrow::Cow::Owned(body.replace(zh, en));
        }
    }
    let mut result = String::with_capacity(body.len() + suffix.len());
    for (i, part) in body.split(": ").enumerate() {
        if i != 0 {
            result.push_str(": ");
        }
        result.push_str(translate(part));
    }
    result.push_str(suffix);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translate_notices_without_changing_names() {
        ACTIVE.set(Language::English);
        assert_eq!(
            message("频道密码错误，还可尝试 3 次"),
            "Incorrect channel password. Attempts left: 3."
        );
        assert_eq!(
            message("消息发送失败：对方已离线"),
            "Message rejected: Recipient offline"
        );
        assert_eq!(message("昵称 进入了 服务器"), "昵称 joined 服务器");
        assert_eq!(
            message("麦克风：录音设备异常：USB: timeout，正在自动重试"),
            "Microphone: Input error: USB: timeout. Retrying automatically."
        );
        assert_eq!(message("USB: Device 1"), "USB: Device 1");
        ACTIVE.set(Language::Chinese);
        assert_eq!(message("昵称 进入了 服务器"), "昵称 进入了 服务器");
    }
}
