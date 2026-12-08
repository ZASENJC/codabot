use super::{
    Op, mapWorkError, ok, optBool, optI64, optNullI64, optNullStr, optRawStr, optStr, reqBool,
    reqStr, reqWorkspaceId,
};
use crate::{
    routes::{Fail, Out, invalidField},
    turn::TurnError,
    workspaceCollab::WorkspaceHub,
};
use coda_work::{SurveyIpExportMode, UpsertSurveyInput};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(super) async fn handle(
    op: Op,
    hub: &Arc<WorkspaceHub>,
    input: &Map<String, Value>,
    cancel: &CancellationToken,
) -> Result<Out, Fail> {
    let adapter = hub.adapter();
    let wsId = reqWorkspaceId(input)?;
    match op {
        Op::SurveysList => {
            let spaceId = optStr(input, "spaceId", 128)?;
            let surveys = adapter
                .listSurveys(&wsId, spaceId, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "surveys": surveys }))
        }
        Op::SurveysGet => {
            let surveyId = reqStr(input, "surveyId", 128)?;
            let survey = adapter
                .getSurvey(&wsId, surveyId, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "survey": survey }))
        }
        Op::SurveysUpsert => {
            let id = optStr(input, "id", 128)?.map(str::to_owned);
            let expectedRevision = optI64(input, "expectedRevision")?;
            let spaceId = optStr(input, "spaceId", 128)?.map(str::to_owned);
            let title = optStr(input, "title", 240)?.map(str::to_owned);
            let introMd = optRawStr(input, "introMd", 200_000)?.map(str::to_owned);
            let introJson = input.get("introJson").filter(|v| !v.is_null()).cloned();
            let fields = input
                .get("fields")
                .or_else(|| input.get("schema"))
                .filter(|v| !v.is_null())
                .cloned();
            let publicSlug = optNullStr(input, "publicSlug", 64)?;
            let isOpen = optBool(input, "isOpen")?;
            let startsAt = optNullI64(input, "startsAt")?;
            let endsAt = optNullI64(input, "endsAt")?;
            let limitPerIp = optI64(input, "limitPerIp")?;
            let privacyNotice = optStr(input, "privacyNotice", 1000)?.map(str::to_owned);
            let allowAttachment = optBool(input, "allowAttachment")?;
            let maxFileBytes = optI64(input, "maxFileBytes")?;
            let turnstileSiteKey = optStr(input, "turnstileSiteKey", 120)?.map(str::to_owned);
            let linkedReportDocId = optNullStr(input, "linkedReportDocId", 128)?;

            let survey = adapter
                .upsertSurvey(
                    &wsId,
                    UpsertSurveyInput {
                        id,
                        expectedRevision,
                        spaceId,
                        title,
                        introMd,
                        introJson,
                        fields,
                        publicSlug,
                        isOpen,
                        startsAt,
                        endsAt,
                        limitPerIp,
                        privacyNotice,
                        allowAttachment,
                        maxFileBytes,
                        turnstileSiteKey,
                        linkedReportDocId,
                    },
                    cancel,
                )
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "survey": survey }))
        }
        Op::SurveysDelete => {
            let surveyId = reqStr(input, "surveyId", 128)?;
            let expectedRevision = optI64(input, "expectedRevision")?;
            let result = adapter
                .deleteSurvey(&wsId, surveyId, expectedRevision, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(result)
        }
        Op::SurveysResponses => {
            let surveyId = reqStr(input, "surveyId", 128)?;
            let limit = optI64(input, "limit")?.unwrap_or(200).clamp(1, 5000) as usize;
            let offset = optI64(input, "offset")?.unwrap_or(0).max(0) as usize;
            let responses = adapter
                .listSurveyResponses(&wsId, surveyId, limit, offset, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "responses": responses }))
        }
        Op::SurveysValidity => {
            let surveyId = reqStr(input, "surveyId", 128)?;
            let responseId = reqStr(input, "responseId", 128)?;
            let isInvalid = reqBool(input, "isInvalid")?;
            let _ = adapter
                .setSurveyResponseValidity(&wsId, surveyId, responseId, isInvalid, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "updated": true }))
        }
        Op::SurveysSummary => {
            let surveyId = reqStr(input, "surveyId", 128)?;
            let summary = adapter
                .getSurveySummary(&wsId, surveyId, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "summary": summary }))
        }
        Op::SurveysImportCsv => {
            let surveyId = reqStr(input, "surveyId", 128)?;
            let csvText = super::reqRawStr(input, "csvText", 1, 20 * 1024 * 1024)?;
            let importedCount = adapter
                .importSurveyCsv(&wsId, surveyId, csvText)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "importedCount": importedCount }))
        }
        Op::SurveysExportCsv => {
            let surveyId = reqStr(input, "surveyId", 128)?;
            let ipMode = match optStr(input, "ipMode", 16)?.unwrap_or("masked") {
                "raw" | "full" => SurveyIpExportMode::Raw,
                "hash" | "masked" | "subnet" => SurveyIpExportMode::Hash,
                "none" | "omit" | "drop" => SurveyIpExportMode::None,
                _ => return Err(invalidField("ipMode")),
            };
            let csv = adapter
                .exportSurveyCsv(&wsId, surveyId, ipMode, cancel)
                .await
                .map_err(mapWorkError)?;
            let safeId: String = surveyId
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                .collect();
            let fileName = if safeId.is_empty() {
                "survey.csv".to_owned()
            } else {
                format!("survey-{safeId}.csv")
            };
            ok(json!({ "csv": csv, "fileName": fileName }))
        }
        _ => Err(TurnError::bad("不支持的调研操作").into()),
    }
}
