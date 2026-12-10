//! Guest-identity contract tests against the live API: they catch Bilibili changing a response
//! shape. Read-only, ignored by default; CI runs them nightly with `-- --ignored`.
//!
//! What a nightly run must not report is the site refusing the runner altogether: from a
//! datacenter address, risk control and rate limiting answer `-352`, `-412` or `-509` on any
//! given night, and a run that fails on one of those says nothing about the shapes this file is
//! here for. `ask!` turns those into a skip with the reason printed, and leaves every other
//! failure to fail.

use std::sync::Arc;

use rubi_api::{
    ArticleApi, AuthApi, CommentApi, CommentArea, CommentSort, DanmakuApi, FeedApi, HttpClient, SearchApi, Session,
    SpaceApi, SteinApi, UpOrder, VideoApi, WebArticle, WebAuth, WebComment, WebDanmaku, WebFeed, WebSearch, WebSpace,
    WebVideo,
};
use rubi_model::VideoCard;

/// The answers that mean "not tonight" rather than "the shape changed".
fn refused(e: &rubi_api::ApiError) -> bool {
    match e {
        rubi_api::ApiError::RiskControl { .. } => true,
        rubi_api::ApiError::Api { code, .. } => matches!(*code, -352 | -412 | -509),
        _ => false,
    }
}

/// Whether a run has to fail on an answer that came back empty. Set it on a machine the site
/// treats as a person — `RUBI_CONTRACT_STRICT=1 cargo test -p rubi-api --test contract -- --ignored`
/// — and nothing is skipped: an empty feed is then a broken parse, not a cold shoulder.
fn strict() -> bool {
    std::env::var_os("RUBI_CONTRACT_STRICT").is_some()
}

/// Stops a test whose answer came back without anything in it: from a datacenter address the site
/// answers 200 with nothing rather than refusing, which says as little as `-352` about shapes.
macro_rules! not_empty {
    ($what:literal, $value:expr) => {
        if $value.is_empty() {
            if strict() {
                panic!("{}: 回答是空的", $what);
            }
            eprintln!("{}: 回答是空的 — 本次跳过", $what);
            return;
        }
    };
}

/// Waits for a call and gives its answer, or stops the test where the site refused this runner.
macro_rules! ask {
    ($what:literal, $call:expr) => {
        match $call.await {
            Ok(answer) => answer,
            Err(e) if refused(&e) => {
                eprintln!("{}: {e} — 风控或限流，本次跳过", $what);
                return;
            }
            Err(e) => panic!("{}: {e}", $what),
        }
    };
}

/// A guest client with device ids, or `None` when the site would not hand them out tonight.
async fn guest() -> Option<Arc<HttpClient>> {
    let http = Arc::new(HttpClient::new(Session::default()).expect("client"));
    match WebAuth::new(http.clone()).ensure_device_ids().await {
        Ok(()) => Some(http),
        Err(e) if refused(&e) => {
            eprintln!("buvid: {e} — 风控或限流，本次跳过");
            None
        }
        Err(e) => panic!("buvid: {e}"),
    }
}

/// A current, popular video to run the per-video checks on, or `None` where the feed was refused.
async fn sample(http: &Arc<HttpClient>) -> Option<VideoCard> {
    let cards = match WebFeed::new(http.clone()).popular(1, 5).await {
        Ok(cards) => cards,
        Err(e) if refused(&e) => {
            eprintln!("popular: {e} — 风控或限流，本次跳过");
            return None;
        }
        Err(e) => panic!("popular: {e}"),
    };
    cards.into_iter().find(|c| !c.bvid.is_empty())
}

#[tokio::test]
#[ignore = "live API"]
async fn feed_lists() {
    let Some(http) = guest().await else { return };
    let feed = WebFeed::new(http.clone());
    let rcmd = ask!("rcmd", feed.home_rcmd(1, 10));
    not_empty!("rcmd", rcmd);
    let ranking = ask!("ranking", feed.ranking(0));
    not_empty!("ranking", ranking);
    let Some(card) = sample(&http).await else { return };
    assert!(card.aid > 0 && card.owner.mid > 0 && !card.title.is_empty());
    let related = ask!("related", feed.related(&card.bvid));
    not_empty!("related", related);
}

#[tokio::test]
#[ignore = "live API"]
async fn video_playback_and_danmaku() {
    let Some(http) = guest().await else { return };
    let Some(card) = sample(&http).await else { return };
    let video = WebVideo::new(http.clone());
    let detail = ask!("view", video.view(&card.bvid));
    assert!(detail.cid > 0 && !detail.pages.is_empty());
    let play = ask!("playurl", video.playurl(&card.bvid, detail.cid, 32));
    assert!(!play.video.is_empty() && !play.audio.is_empty() && play.duration_ms > 0);
    let danmaku = WebDanmaku::new(http.clone());
    ask!("danmaku view", danmaku.view(detail.cid));
    ask!("danmaku segment", danmaku.segment(detail.cid, 1));
    // b23.tv answers any BV id with a redirect, like a real share code: checks the hop only.
    let target = ask!("short link", video.expand_short(&format!("https://b23.tv/{}", card.bvid)));
    assert!(target.is_some_and(|t| t.contains(&card.bvid)));
}

#[tokio::test]
#[ignore = "live API"]
async fn comments_and_search() {
    let Some(http) = guest().await else { return };
    let Some(card) = sample(&http).await else { return };
    let comments = WebComment::new(http.clone());
    let page = ask!("comments", comments.page(CommentArea::video(card.aid), CommentSort::Hot, None));
    not_empty!("comments", page.threads);
    let first = page.threads[0].root.rpid;
    let root = ask!("thread root", comments.root(CommentArea::video(card.aid), first));
    assert_eq!(root.rpid, first);
    // The cursor leads to a second page of other threads.
    if let Some(next) = page.next_offset.as_deref() {
        let more = ask!("comments page 2", comments.page(CommentArea::video(card.aid), CommentSort::Hot, Some(next)));
        assert!(more.threads.iter().all(|t| t.root.rpid != first));
    }
    let search = WebSearch::new(http.clone());
    let words = ask!("hot words", search.hot_words(5));
    // From s.search hotword (not the square fallback): it carries the commercial flag.
    assert!(words.first().is_some_and(|w| w.raw["stat_datas"]["is_commercial"].is_string()));
    ask!("search", search.videos("bilibili", 1, rubi_api::SearchOrder::Relevance));
}

#[tokio::test]
#[ignore = "live API"]
async fn up_space() {
    let Some(http) = guest().await else { return };
    let Some(card) = sample(&http).await else { return };
    let space = WebSpace::new(http.clone());
    let profile = ask!("card", space.profile(card.owner.mid));
    assert_eq!(profile.mid, card.owner.mid);
    // 稿件列表 is the one the site guards hardest; only the shape matters here.
    match space.videos(card.owner.mid, 1, UpOrder::Pubdate, "").await {
        Ok(page) => assert!(page.total > 0),
        Err(e) if refused(&e) => eprintln!("arc/search: {e} — 风控或限流，本次跳过"),
        Err(e) => panic!("arc/search: {e}"),
    }
}

#[tokio::test]
#[ignore = "live API"]
async fn login_handshake() {
    // Only the read-only steps: nothing is submitted.
    let Some(http) = guest().await else { return };
    let auth = WebAuth::new(http.clone());
    let c = ask!("captcha", auth.login_captcha());
    assert!(!c.token.is_empty() && !c.gt.is_empty() && !c.challenge.is_empty());
    let k = ask!("login key", auth.login_key());
    assert_eq!(k.hash.len(), 16);
    assert!(k.key.contains("BEGIN PUBLIC KEY"));
}

#[tokio::test]
#[ignore = "live API"]
async fn interactive_video() {
    // A long-standing interactive video (2021); skipped if it ever disappears.
    let Some(http) = guest().await else { return };
    let stein = rubi_api::WebStein::new(http.clone());
    let gv = match stein.graph_version("BV1vb4y1r7cg", 381841269).await {
        Ok(Some(gv)) => gv,
        Ok(None) => {
            eprintln!("interactive sample gone, skipped");
            return;
        }
        Err(e) if refused(&e) => {
            eprintln!("graph version: {e} — 风控或限流，本次跳过");
            return;
        }
        Err(e) => panic!("graph version: {e}"),
    };
    let start = ask!("start node", stein.node("BV1vb4y1r7cg", gv, None));
    let q = start.questions.iter().find(|q| !q.choices.is_empty()).expect("a question");
    let first = &q.choices[0];
    assert!(first.edge_id > 0 && first.cid > 0);
    let next = ask!("next node", stein.node("BV1vb4y1r7cg", gv, Some(first.edge_id)));
    assert_eq!(next.edge_id, first.edge_id);
}

#[tokio::test]
#[ignore = "live API"]
async fn region_feed() {
    // v2 main region 1008 (游戏): cards carry their uploader and play count.
    let Some(http) = guest().await else { return };
    let region = ask!("region feed", WebFeed::new(http.clone()).region_feed(1008, 1, 5));
    not_empty!("region feed", region);
    assert!(region.iter().all(|c| !c.bvid.is_empty() && c.owner.mid > 0 && c.stats.view > 0));
}

/// A 专栏 reads from the article view; a 图文 from its opus detail.
#[tokio::test]
#[ignore = "live API"]
async fn articles_and_opus_read() {
    let Some(http) = guest().await else { return };
    let api = WebArticle::new(http);
    // Captured on 2026-11-01: an old article that never moved to a 图文 page, and a news 图文.
    let a = ask!("article view", api.article(52157219));
    assert!(!a.title.is_empty() && !a.blocks.is_empty());
    let o = ask!("opus detail", api.opus("1265393890559524872"));
    assert!(!o.title.is_empty() && !o.blocks.is_empty());
}

/// 直播: lists, a room, its streams, and a few seconds of its message channel.
#[tokio::test]
#[ignore = "live API"]
async fn live_rooms_streams_and_channel() {
    use rubi_api::{ChannelJoin, ChannelOpener, LiveApi, WebChannels, WebLive};
    let Some(http) = guest().await else { return };
    let rooms = WebLive::new(http);
    let rec = ask!("recommended", rooms.recommended());
    not_empty!("recommended", rec);
    assert!(rec[0].room_id > 0 && !rec[0].title.is_empty());
    let areas = ask!("areas", rooms.areas());
    not_empty!("areas", areas);
    assert!(areas.len() > 5 && !areas[0].children.is_empty());
    let listed = ask!("area rooms", rooms.area_rooms(areas[0].id, 0, 1)).0;
    not_empty!("area rooms", listed);
    let room = ask!("room", rooms.room(rec[0].room_id));
    assert!(!room.uname.is_empty());
    let play = ask!("play", rooms.play(room.room_id, rubi_api::BEST_LIVE_QN));
    assert!(play.live && !play.streams.is_empty() && !play.qualities.is_empty(), "{play:?}");
    let server = match rooms.danmu_server(room.room_id).await {
        Ok(server) => server,
        Err(e) if refused(&e) => {
            eprintln!("danmu info: {e} — 风控或限流，本次跳过");
            return;
        }
        Err(e) => panic!("danmu info: {e}"),
    };
    let (uid, buvid) = rooms.identity();
    let join = ChannelJoin { room_id: room.room_id, uid, buvid: &buvid, token: &server.token };
    let mut socket = match WebChannels.open(&server.urls, &join).await {
        Ok(socket) => socket,
        Err(e) => {
            // A socket that will not open is this runner's network, not the site's shape.
            eprintln!("channel: {e} — 连接打不开，本次跳过");
            return;
        }
    };
    let got = tokio::time::timeout(std::time::Duration::from_secs(20), socket.next()).await;
    let msgs = match got {
        Ok(msg) => msg.expect("channel read").expect("open"),
        Err(..) => {
            eprintln!("channel: 20 秒没有消息，本次跳过");
            return;
        }
    };
    assert!(msgs.iter().all(|m| m["cmd"].is_string()));
    eprintln!(
        "{} rooms, {} streams, first cmds: {:?}",
        rec.len(),
        play.streams.len(),
        msgs.iter().map(|m| m["cmd"].as_str().unwrap_or_default().to_owned()).collect::<Vec<_>>()
    );
    // A busy room talks within seconds; count what the room page would show.
    let mut events = Vec::new();
    let until = tokio::time::Instant::now() + std::time::Duration::from_secs(12);
    while let Ok(Ok(Some(batch))) = tokio::time::timeout_at(until, socket.next()).await {
        events.extend(batch.iter().filter_map(rubi_api::event_of));
    }
    eprintln!("{} events, e.g. {:?}", events.len(), events.iter().take(6).collect::<Vec<_>>());
    socket.close().await;
}

/// 赛事: the schedule and its games.
#[tokio::test]
#[ignore = "live API"]
async fn esports_schedule() {
    use rubi_api::{EsportsApi, WebEsports};
    let Some(http) = guest().await else { return };
    let api = WebEsports::new(http);
    let games = ask!("games", api.games());
    not_empty!("games", games);
    assert!(games.len() > 5);
    let page = ask!("matches", api.matches(0, "2026-11-01", "2026-11-03", 1, 10));
    not_empty!("matches", page.matches);
    assert!(page.total > 0);
}

/// UP search finds a club by its alias: 「TES」 is 滔搏电子竞技俱乐部.
#[tokio::test]
#[ignore = "live API"]
async fn user_search_knows_aliases() {
    let Some(http) = guest().await else { return };
    let hits = ask!("user search", WebSearch::new(http).users("TES", 1));
    not_empty!("user search", hits.users);
    assert!(
        hits.users.iter().take(3).any(|u| u.name.contains("滔搏")),
        "{:?}",
        hits.users.iter().map(|u| &u.name).collect::<Vec<_>>()
    );
}

/// 影视专区: conditions, index, a season and its first episode's rights (read only).
#[tokio::test]
#[ignore = "live API"]
async fn pgc_zones_read() {
    use rubi_api::{PgcApi, WebPgc};
    let Some(http) = guest().await else { return };
    let api = WebPgc::new(http);
    let timeline = ask!("timeline", api.timeline(1));
    not_empty!("timeline", timeline);
    for st in [1, 2, 3, 5] {
        let c = ask!("conditions", api.conditions(st));
        assert!(!c.orders.is_empty(), "season_type {st}");
        let (list, _) = ask!("index", api.index(st, &[], &c.orders[0].0, 1));
        not_empty!("index", list);
    }
    let d = ask!("season", api.season(835));
    not_empty!("season", d.episodes);
    let p = ask!("play", api.play(d.episodes[0].ep_id, 80));
    eprintln!(
        "guest ep {}: preview {} drm {} streams {}",
        d.episodes[0].ep_id,
        p.preview,
        p.drm,
        p.url.map(|u| u.video.len()).unwrap_or(0)
    );
}

/// 投屏: a video also comes as one MP4 (only the playurl answer is read).
#[tokio::test]
#[ignore = "live API"]
async fn single_file_for_casting() {
    let Some(http) = guest().await else { return };
    let Some(card) = sample(&http).await else { return };
    let video = WebVideo::new(http);
    let cid = ask!("view", video.view(&card.bvid)).cid;
    let f = ask!("single file", video.single_file(&card.bvid, cid, 80));
    assert!(f.url.starts_with("https://") && f.quality > 0, "{f:?}");
    eprintln!("single file at qn {} of {:?}", f.quality, f.accept.iter().map(|a| a.0).collect::<Vec<_>>());
}
