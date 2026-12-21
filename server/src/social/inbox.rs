//! Cross-conversation discovery. Derive both sides of every DM from the
//! authenticated user and a current friendship, never from request parameters.
use super::*;

pub(super) fn search(q: &Value) -> Result<&str> {
    let query = match q.get("query") {
        None => "",
        Some(_) => field(q, "query")?.trim(),
    };
    if query.chars().count() > 128 || query.contains(char::from(0)) {
        return Err(Client("搜索内容最长 128 个字符"));
    }
    Ok(query)
}

pub(super) fn page(db: &Connection, me: Id, q: &Value) -> Result<Value> {
    let query = search(q)?;
    let before = match q.get("before") {
        Some(_) => id(q, "before")?,
        None => i64::MAX,
    };
    let filter = match q.get("filter") {
        Some(_) => field(q, "filter")?,
        None => "all",
    };
    // Drive sparse filters from their small indexes instead of looking up
    // a bookmark, pin or reply for every message in every visible room.
    let candidates = match filter {
        "all" | "unread" => None,
        "saved" => Some("SELECT message mid FROM bookmarks WHERE reader=?1 AND message<?2"),
        "pinned" => Some("SELECT message mid FROM message_pins WHERE message<?2"),
        "files" => Some("SELECT id mid FROM messages WHERE filename IS NOT NULL AND id<?2"),
        "replies" => Some(
            "SELECT r.message mid FROM message_replies r JOIN messages p ON p.id=r.parent
                        WHERE p.sender=?1 AND r.message<?2",
        ),
        _ => return Err(Client("无效的收件箱筛选条件")),
    };
    // Only the newest 31 matches per conversation can enter the global page.
    // Apply search and read positions *before* this limit, so rare matches and
    // unread messages behind a long run of our own posts remain reachable.
    let channel_range = if filter == "unread" {
        "x.channel=c.id AND x.id>coalesce(cr.last_id,0) AND x.sender!=?1"
    } else {
        "x.channel=c.id"
    };
    let dm_range = if filter == "unread" {
        "x.sender=u.id AND x.recipient=?1 AND x.id>coalesce(dr.last_id,0)"
    } else {
        "x.recipient IS NOT NULL AND min(x.sender,x.recipient)=min(u.id,?1)
         AND max(x.sender,x.recipient)=max(u.id,?1)"
    };
    let recent = |range: &str, source: &str| {
        let matching = if query.is_empty() {
            String::new()
        } else {
            format!(
                "AND ({source} OR instr(lower(x.body),lower(?3)) OR instr(lower(x.filename),lower(?3))
                  OR instr(lower((SELECT name FROM users WHERE id=x.sender)),lower(?3)))"
            )
        };
        format!(
            "SELECT x.id FROM messages x WHERE {range} AND x.id<?2 {matching} ORDER BY x.id DESC LIMIT 31"
        )
    };
    let visible = if let Some(candidates) = candidates {
        format!(
            "SELECT m.id,coalesce(c.server,0),coalesce(s.name,''),coalesce(c.id,u.id),
                   coalesce(c.name,u.name),coalesce(cr.last_id,dr.last_id,0)
            FROM ({candidates}) hit CROSS JOIN messages m ON m.id=hit.mid
            LEFT JOIN channels c ON c.id=m.channel
            LEFT JOIN servers s ON s.id=c.server
            LEFT JOIN memberships a ON a.server=c.server AND a.user=?1
            LEFT JOIN users u ON u.id=CASE WHEN m.sender=?1 THEN m.recipient
                                          WHEN m.recipient=?1 THEN m.sender END
            LEFT JOIN channel_reads cr ON cr.channel=c.id AND cr.reader=?1
            LEFT JOIN dm_reads dr ON dr.peer=u.id AND dr.reader=?1
            WHERE (a.user IS NOT NULL OR u.id IN (SELECT peer FROM peers))"
        )
    } else {
        format!(
            "SELECT m.id,s.id,s.name,c.id,c.name,coalesce(cr.last_id,0)
            FROM memberships a JOIN servers s ON s.id=a.server
            JOIN channels c ON c.server=s.id
            LEFT JOIN channel_reads cr ON cr.reader=?1 AND cr.channel=c.id
            CROSS JOIN messages m ON m.id IN ({channel})
            WHERE a.user=?1
            UNION ALL
            SELECT m.id,0,'',u.id,u.name,coalesce(dr.last_id,0)
            FROM peers JOIN users u ON u.id=peers.peer
            LEFT JOIN dm_reads dr ON dr.reader=?1 AND dr.peer=u.id
            CROSS JOIN messages m ON m.id IN ({dm})",
            channel = recent(
                channel_range,
                "instr(lower(s.name),lower(?3)) OR instr(lower(c.name),lower(?3))"
            ),
            dm = recent(dm_range, "instr(lower(u.name),lower(?3))")
        )
    };
    let search_hits = if candidates.is_some() && !query.is_empty() {
        "AND (instr(lower(m.body),lower(?3)) OR instr(lower(author.name),lower(?3))
             OR instr(lower(m.filename),lower(?3)) OR instr(lower(v.community),lower(?3))
             OR instr(lower(v.source),lower(?3)))"
    } else {
        ""
    };
    let sql = format!(
        "WITH peers AS (
            SELECT CASE WHEN sender=?1 THEN recipient ELSE sender END AS peer
            FROM friends WHERE accepted=1 AND (sender=?1 OR recipient=?1)
         ), visible(mid,server,community,target,source,last_id) AS ({visible})
         SELECT m.id,m.sender,author.name,substr(m.body,1,240),m.sent_at,m.filename,
                v.server,v.community,v.target,v.source,m.sender!=?1 AND m.id>v.last_id
         FROM visible v CROSS JOIN messages m ON m.id=v.mid JOIN users author ON author.id=m.sender
         WHERE (NOT ?4 OR m.sender!=?1) {search_hits}
         ORDER BY m.id DESC LIMIT 31"
    );
    let mut page = list(
        db,
        &sql,
        params![me, before, query, filter == "replies"],
        |r| {
            Ok(json!({
                "id":r.get::<_,Id>(0)?, "sender":r.get::<_,Id>(1)?, "name":r.get::<_,String>(2)?,
                "text":r.get::<_,String>(3)?, "time":r.get::<_,Id>(4)?,
                "filename":r.get::<_,Option<String>>(5)?, "server":r.get::<_,Id>(6)?,
                "community":r.get::<_,String>(7)?, "target":r.get::<_,Id>(8)?,
                "source":r.get::<_,String>(9)?, "unread":r.get::<_,bool>(10)?
            }))
        },
    )?;
    let items = page["items"].as_array_mut().unwrap();
    let more = items.len() > 30;
    items.truncate(30);
    page["more"] = json!(more);
    Ok(page)
}
